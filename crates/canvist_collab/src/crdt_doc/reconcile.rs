//! Structural and incremental CRDT-to-Document reconciliation, enforcing
//! `MAX_BLOCK_DEPTH` and schema-rejection hiding.

use std::sync::Arc;

use canvist_crdt::ChangeSet;
use canvist_crdt::CrdtDoc;
use canvist_crdt::NodeId as CrdtNodeId;
use canvist_crdt::PropKey as CrdtPropKey;
use canvist_crdt::TextInsertEvent;
use canvist_crdt::Value as CrdtValue;
use canvist_model::BlockId;
use canvist_model::BlockTree;
use canvist_model::BlockTypeId;
use canvist_model::Commit;
use canvist_model::ContentKind;
use canvist_model::Document;
use canvist_model::MarkSet;
use canvist_model::Point;
use canvist_model::Schema;
use canvist_model::Transaction;
use rustc_hash::FxBuildHasher;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;

use super::BlockMap;
use super::codec::SLOT_BLOCK_TYPE;
use super::codec::crdt_node_block_id;
use super::codec::read_block_attrs;
use super::inline::read_block_inline;
use super::inline::read_block_inline_node;
use super::inline::sync_block_inline;
use crate::CollabError;
use crate::MAX_BLOCK_DEPTH;

/// Read the schema-valid [`BlockTypeId`] of `node`, if live and recognized.
fn read_node_block_type(node: &canvist_crdt::TreeNode, schema: &Schema) -> Option<BlockTypeId> {
	if node.deleted.value {
		return None;
	}

	let CrdtValue::Str(name) = node.prop(&CrdtPropKey::Slot(SLOT_BLOCK_TYPE))? else {
		return None;
	};

	schema.block_type(name)
}

/// Read the schema-valid [`BlockTypeId`] of `crdt_id`, if any.
pub(crate) fn read_block_type(
	crdt: &CrdtDoc,
	crdt_id: CrdtNodeId,
	schema: &Schema,
) -> Option<BlockTypeId> {
	read_node_block_type(crdt.tree().get(crdt_id)?, schema)
}

/// Check that every live descendant under `root_parent` stays within `MAX_BLOCK_DEPTH`.
pub(crate) fn check_crdt_depth(crdt: &CrdtDoc, root_parent: CrdtNodeId) -> Result<(), CollabError> {
	let mut stack: Vec<(CrdtNodeId, usize)> = crdt
		.tree()
		.children(root_parent)
		.map(|child| (child, 1))
		.collect();

	while let Some((node_id, depth)) = stack.pop() {
		if depth > MAX_BLOCK_DEPTH {
			return Err(CollabError::BlockDepthLimit);
		}

		for child in crdt.tree().children(node_id) {
			stack.push((child, depth + 1));
		}
	}

	Ok(())
}

/// Build a fresh [`Document`] from the CRDT subtree rooted at `root_parent`,
/// populating `block_map` and counting schema-rejected hidden blocks.
pub(crate) fn build_document(
	crdt: &CrdtDoc,
	root_parent: CrdtNodeId,
	schema: &Arc<Schema>,
	client: u32,
) -> Result<(Document, BlockMap, u32), CollabError> {
	check_crdt_depth(crdt, root_parent)?;

	let cap = crdt.tree().node_count();
	let mut block_map = BlockMap::with_capacity(cap);
	let mut seen_ids = FxHashSet::with_capacity_and_hasher(cap, FxBuildHasher);
	let mut rejected = 0u32;
	let trees = read_children_trees(
		crdt,
		root_parent,
		None,
		schema,
		&mut block_map,
		&mut seen_ids,
		&mut rejected,
	);

	let doc = Document::from_trees(schema.clone(), client, trees)?;

	Ok((doc, block_map, rejected))
}

/// Read all schema-valid child [`BlockTree`]s under `parent_crdt`.
pub(crate) fn read_children_trees(
	crdt: &CrdtDoc,
	parent_crdt: CrdtNodeId,
	parent_kind: Option<BlockTypeId>,
	schema: &Schema,
	block_map: &mut BlockMap,
	seen_ids: &mut FxHashSet<BlockId>,
	rejected: &mut u32,
) -> Vec<BlockTree> {
	let mut out = Vec::with_capacity(crdt.tree().child_count(parent_crdt));

	for child_crdt in crdt.tree().children(parent_crdt) {
		if let Some(tree) = read_single_tree(
			crdt,
			child_crdt,
			parent_kind,
			schema,
			block_map,
			seen_ids,
			rejected,
		) {
			out.push(tree);
		} else {
			*rejected += 1;
		}
	}

	out
}

fn read_single_tree(
	crdt: &CrdtDoc,
	crdt_id: CrdtNodeId,
	parent_kind: Option<BlockTypeId>,
	schema: &Schema,
	block_map: &mut BlockMap,
	seen_ids: &mut FxHashSet<BlockId>,
	rejected: &mut u32,
) -> Option<BlockTree> {
	let node = crdt.tree().get(crdt_id)?;
	let kind = read_node_block_type(node, schema)?;

	if !schema.allows_child(parent_kind, kind) {
		return None;
	}

	let block_id = crdt_node_block_id(node)?;

	if !seen_ids.insert(block_id) {
		return None;
	}

	let attrs = read_block_attrs(node);

	let tree = match &schema.block(kind).content {
		ContentKind::Inline => {
			let stream_id = node.stream?;
			let inline = read_block_inline_node(crdt, node, schema);
			block_map.register(block_id, crdt_id, Some(stream_id));

			BlockTree::text(block_id, kind, inline).with_attrs(attrs)
		}
		ContentKind::Blocks(_) => {
			block_map.register(block_id, crdt_id, None);
			let children = read_children_trees(
				crdt,
				crdt_id,
				Some(kind),
				schema,
				block_map,
				seen_ids,
				rejected,
			);

			BlockTree::container(block_id, kind, children).with_attrs(attrs)
		}
		ContentKind::Leaf => {
			block_map.register(block_id, crdt_id, None);

			BlockTree::leaf(block_id, kind).with_attrs(attrs)
		}
	};

	Some(tree)
}

/// Apply incremental CRDT [`ChangeSet`] mutations to `doc`, returning the model
/// [`Commit`] and optional updated count of schema-rejected hidden blocks.
pub(crate) fn reconcile_changes(
	crdt: &CrdtDoc,
	root_parent: CrdtNodeId,
	block_map: &mut BlockMap,
	schema: &Schema,
	doc: &mut Document,
	changes: &ChangeSet,
) -> Result<(Commit, Option<u32>), CollabError> {
	if changes.is_empty() {
		return Ok((doc.transaction().commit(), None));
	}

	if is_fast_text_only(changes) {
		let commit = apply_fast_text_inserts(block_map, doc, &changes.text_inserts)?;

		return Ok((commit, None));
	}

	let has_type_change = changes
		.props
		.iter()
		.any(|(_, key)| *key == CrdtPropKey::Slot(SLOT_BLOCK_TYPE));

	if !changes.full_sync && changes.nodes.is_empty() && !has_type_change {
		let commit = reconcile_inplace_edits(crdt, block_map, schema, doc, changes)?;

		return Ok((commit, None));
	}

	let (commit, rejected) = reconcile_structural(crdt, root_parent, block_map, schema, doc)?;

	Ok((commit, Some(rejected)))
}

fn is_fast_text_only(changes: &ChangeSet) -> bool {
	!changes.full_sync
		&& changes.nodes.is_empty()
		&& changes.props.is_empty()
		&& changes.streams.is_empty()
		&& !changes.text_inserts.is_empty()
}

fn apply_fast_text_inserts(
	block_map: &BlockMap,
	doc: &mut Document,
	events: &[TextInsertEvent],
) -> Result<Commit, CollabError> {
	let mut txn = doc.transaction();

	for event in events {
		apply_one_fast_insert(block_map, &mut txn, event)?;
	}

	Ok(txn.commit())
}

fn apply_one_fast_insert(
	block_map: &BlockMap,
	txn: &mut Transaction<'_>,
	event: &TextInsertEvent,
) -> Result<(), CollabError> {
	let Some(block_id) = block_map.single_stream_block(event.stream) else {
		return Ok(());
	};

	if txn.doc().block(block_id).is_some() {
		let offset = u32::try_from(event.offset).map_err(|_| CollabError::Diverged)?;
		txn.insert_text(Point::new(block_id, offset), &event.text, MarkSet::empty())?;
	}

	Ok(())
}

fn reconcile_inplace_edits(
	crdt: &CrdtDoc,
	block_map: &BlockMap,
	schema: &Schema,
	doc: &mut Document,
	changes: &ChangeSet,
) -> Result<Commit, CollabError> {
	let mut txn = doc.transaction();
	reconcile_touched_props(crdt, block_map, schema, &changes.props, &mut txn)?;

	let touched_streams: FxHashSet<CrdtNodeId> = changes.streams.iter().copied().collect();

	for event in &changes.text_inserts {
		if !touched_streams.contains(&event.stream) {
			apply_one_fast_insert(block_map, &mut txn, event)?;
		}
	}

	reconcile_touched_streams(crdt, block_map, schema, &touched_streams, &mut txn)?;

	Ok(txn.commit())
}

fn reconcile_touched_props(
	crdt: &CrdtDoc,
	block_map: &BlockMap,
	schema: &Schema,
	props: &[(CrdtNodeId, CrdtPropKey)],
	txn: &mut Transaction<'_>,
) -> Result<(), CollabError> {
	let mut targets: Vec<(BlockId, CrdtNodeId)> = props
		.iter()
		.filter_map(|(crdt_id, _)| Some((block_map.block_of(*crdt_id)?, *crdt_id)))
		.collect();
	targets.sort_unstable();
	targets.dedup();

	for (block_id, crdt_id) in targets {
		sync_block_meta(crdt, crdt_id, block_id, schema, txn)?;
	}

	Ok(())
}

fn reconcile_touched_streams(
	crdt: &CrdtDoc,
	block_map: &BlockMap,
	schema: &Schema,
	touched: &FxHashSet<CrdtNodeId>,
	txn: &mut Transaction<'_>,
) -> Result<(), CollabError> {
	let mut sorted: Vec<CrdtNodeId> = touched.iter().copied().collect();
	sorted.sort_unstable();

	for stream_id in sorted {
		block_map.visit_stream_blocks(stream_id, |crdt_id, block_id| {
			sync_block_inline(crdt, crdt_id, block_id, schema, txn)
		})?;
	}

	Ok(())
}

fn sync_block_meta(
	crdt: &CrdtDoc,
	crdt_id: CrdtNodeId,
	block_id: BlockId,
	schema: &Schema,
	txn: &mut Transaction<'_>,
) -> Result<(), CollabError> {
	let Some(node) = crdt.tree().get(crdt_id) else {
		return Ok(());
	};
	let Some(block) = txn.doc().block(block_id) else {
		return Ok(());
	};
	let Some(kind) = read_node_block_type(node, schema) else {
		return Ok(());
	};
	let attrs = read_block_attrs(node);

	if (block.kind() != kind || block.attrs() != &attrs)
		&& schema.block(block.kind()).content == schema.block(kind).content
	{
		txn.set_block(block_id, kind, attrs)?;
	}

	Ok(())
}

/// Desired placement of one visible block in the shared CRDT tree.
struct DesiredBlock {
	crdt_id: CrdtNodeId,
	block_id: BlockId,
	kind: BlockTypeId,
	children: Vec<BlockId>,
}

/// Mutable state threaded through `collect_desired_level`.
#[derive(Default)]
struct DesiredCollector {
	block_map: BlockMap,
	desired: FxHashMap<BlockId, DesiredBlock>,
	rejected: u32,
}

fn reconcile_structural(
	crdt: &CrdtDoc,
	root_parent: CrdtNodeId,
	block_map: &mut BlockMap,
	schema: &Schema,
	doc: &mut Document,
) -> Result<(Commit, u32), CollabError> {
	if doc.children(None).is_empty() {
		return reconcile_empty_doc(crdt, root_parent, block_map, schema, doc);
	}

	let mut collector = DesiredCollector::default();
	let desired_roots = collect_desired_level(crdt, root_parent, None, 1, schema, &mut collector)?;

	let mut txn = doc.transaction();
	remove_vanished_under(&mut txn, None, &collector.desired, schema)?;
	reconcile_level(
		crdt,
		&mut txn,
		None,
		&desired_roots,
		&collector.desired,
		schema,
	)?;

	*block_map = collector.block_map;

	Ok((txn.commit(), collector.rejected))
}

fn reconcile_empty_doc(
	crdt: &CrdtDoc,
	root_parent: CrdtNodeId,
	block_map: &mut BlockMap,
	schema: &Schema,
	doc: &mut Document,
) -> Result<(Commit, u32), CollabError> {
	let cap = crdt.tree().node_count();
	let mut next_map = BlockMap::with_capacity(cap);
	let mut seen_ids = FxHashSet::with_capacity_and_hasher(cap, FxBuildHasher);
	let mut rejected = 0u32;
	let trees = read_visible_trees(
		crdt,
		root_parent,
		None,
		1,
		schema,
		&mut next_map,
		&mut seen_ids,
		&mut rejected,
	)?;

	let mut txn = doc.transaction();

	if !trees.is_empty() {
		txn.insert_blocks(None, 0, trees)?;
	}

	*block_map = next_map;

	Ok((txn.commit(), rejected))
}

#[allow(clippy::too_many_arguments)]
fn read_visible_trees(
	crdt: &CrdtDoc,
	parent_crdt: CrdtNodeId,
	parent_kind: Option<BlockTypeId>,
	depth: usize,
	schema: &Schema,
	block_map: &mut BlockMap,
	seen_ids: &mut FxHashSet<BlockId>,
	rejected: &mut u32,
) -> Result<Vec<BlockTree>, CollabError> {
	let mut out = Vec::with_capacity(crdt.tree().child_count(parent_crdt));

	for child_crdt in crdt.tree().children(parent_crdt) {
		if let Some(tree) = read_one_visible_tree(
			crdt,
			child_crdt,
			parent_kind,
			depth,
			schema,
			block_map,
			seen_ids,
			rejected,
		)? {
			out.push(tree);
		}
	}

	Ok(out)
}

/// Validate a live CRDT node against the schema and duplicate-id set before
/// constructing a [`BlockTree`] during initial document load.
fn validate_visible_node<'a>(
	crdt: &'a CrdtDoc,
	crdt_id: CrdtNodeId,
	parent_kind: Option<BlockTypeId>,
	schema: &Schema,
	seen_ids: &mut FxHashSet<BlockId>,
	rejected: &mut u32,
) -> Option<(&'a canvist_crdt::TreeNode, BlockTypeId, BlockId)> {
	let node = crdt.tree().get(crdt_id)?;

	if node.deleted.value {
		return None;
	}

	let Some(kind) =
		read_node_block_type(node, schema).filter(|&kind| schema.allows_child(parent_kind, kind))
	else {
		*rejected += 1;

		return None;
	};

	let Some(block_id) = crdt_node_block_id(node).filter(|&id| seen_ids.insert(id)) else {
		*rejected += 1;

		return None;
	};

	Some((node, kind, block_id))
}

/// Materialise a single visible CRDT subtree into a [`BlockTree`], enforcing
/// schema nesting and [`MAX_BLOCK_DEPTH`] in one pass.
#[allow(clippy::too_many_arguments)]
fn read_one_visible_tree(
	crdt: &CrdtDoc,
	crdt_id: CrdtNodeId,
	parent_kind: Option<BlockTypeId>,
	depth: usize,
	schema: &Schema,
	block_map: &mut BlockMap,
	seen_ids: &mut FxHashSet<BlockId>,
	rejected: &mut u32,
) -> Result<Option<BlockTree>, CollabError> {
	let Some((node, kind, block_id)) =
		validate_visible_node(crdt, crdt_id, parent_kind, schema, seen_ids, rejected)
	else {
		return Ok(None);
	};

	if depth > MAX_BLOCK_DEPTH {
		return Err(CollabError::BlockDepthLimit);
	}

	let attrs = read_block_attrs(node);

	let tree = match &schema.block(kind).content {
		ContentKind::Inline => {
			let Some(stream_id) = node.stream else {
				*rejected += 1;

				return Ok(None);
			};
			let inline = read_block_inline_node(crdt, node, schema);
			block_map.register(block_id, crdt_id, Some(stream_id));

			BlockTree::text(block_id, kind, inline).with_attrs(attrs)
		}
		ContentKind::Blocks(_) => {
			block_map.register(block_id, crdt_id, None);
			let children = read_visible_trees(
				crdt,
				crdt_id,
				Some(kind),
				depth + 1,
				schema,
				block_map,
				seen_ids,
				rejected,
			)?;

			BlockTree::container(block_id, kind, children).with_attrs(attrs)
		}
		ContentKind::Leaf => {
			block_map.register(block_id, crdt_id, None);

			BlockTree::leaf(block_id, kind).with_attrs(attrs)
		}
	};

	Ok(Some(tree))
}

fn collect_desired_level(
	crdt: &CrdtDoc,
	parent_crdt: CrdtNodeId,
	parent_kind: Option<BlockTypeId>,
	depth: usize,
	schema: &Schema,
	collector: &mut DesiredCollector,
) -> Result<Vec<BlockId>, CollabError> {
	let mut siblings = Vec::new();

	for child_crdt in crdt.tree().children(parent_crdt) {
		if let Some(block_id) =
			collect_one_block(crdt, child_crdt, parent_kind, depth, schema, collector)?
		{
			siblings.push(block_id);
		}
	}

	Ok(siblings)
}

fn collect_one_block(
	crdt: &CrdtDoc,
	child_crdt: CrdtNodeId,
	parent_kind: Option<BlockTypeId>,
	depth: usize,
	schema: &Schema,
	collector: &mut DesiredCollector,
) -> Result<Option<BlockId>, CollabError> {
	let node = crdt.tree().get(child_crdt);

	if node.is_some_and(|item| item.deleted.value) {
		return Ok(None);
	}

	let Some((block_id, kind, stream_id)) =
		validate_child_block(crdt, child_crdt, parent_kind, schema, &collector.desired)
	else {
		collector.rejected += 1;

		return Ok(None);
	};

	if depth > MAX_BLOCK_DEPTH {
		return Err(CollabError::BlockDepthLimit);
	}

	collector
		.block_map
		.register(block_id, child_crdt, stream_id);

	let children = if matches!(schema.block(kind).content, ContentKind::Blocks(_)) {
		collect_desired_level(crdt, child_crdt, Some(kind), depth + 1, schema, collector)?
	} else {
		Vec::new()
	};

	collector.desired.insert(
		block_id,
		DesiredBlock {
			crdt_id: child_crdt,
			block_id,
			kind,
			children,
		},
	);

	Ok(Some(block_id))
}

fn validate_child_block(
	crdt: &CrdtDoc,
	child_crdt: CrdtNodeId,
	parent_kind: Option<BlockTypeId>,
	schema: &Schema,
	seen: &FxHashMap<BlockId, DesiredBlock>,
) -> Option<(BlockId, BlockTypeId, Option<CrdtNodeId>)> {
	let node = crdt.tree().get(child_crdt)?;
	let kind = read_block_type(crdt, child_crdt, schema)?;

	if !schema.allows_child(parent_kind, kind) {
		return None;
	}

	let block_id = crdt_node_block_id(node)?;

	if seen.contains_key(&block_id) {
		return None;
	}

	let is_inline = matches!(schema.block(kind).content, ContentKind::Inline);

	if is_inline && node.stream.is_none() {
		return None;
	}

	let stream_id = is_inline.then_some(node.stream).flatten();

	Some((block_id, kind, stream_id))
}

/// Remove blocks that disappeared from the desired CRDT snapshot or changed
/// content kind (container vs text/leaf) in reverse index order so earlier
/// sibling indices stay stable during removal.
fn remove_vanished_under(
	txn: &mut Transaction<'_>,
	parent: Option<BlockId>,
	desired: &FxHashMap<BlockId, DesiredBlock>,
	schema: &Schema,
) -> Result<(), CollabError> {
	let current_children: Vec<BlockId> = txn.doc().children(parent).to_vec();

	for child in current_children.into_iter().rev() {
		if block_should_be_removed(txn.doc(), child, desired, schema) {
			if let Some(index) = txn.doc().index_in_parent(child) {
				txn.remove_blocks(parent, index, 1)?;
			}

			continue;
		}

		if is_container_block(txn.doc(), child, schema) {
			remove_vanished_under(txn, Some(child), desired, schema)?;
		}
	}

	Ok(())
}

fn block_should_be_removed(
	doc: &Document,
	child: BlockId,
	desired: &FxHashMap<BlockId, DesiredBlock>,
	schema: &Schema,
) -> bool {
	let Some(target) = desired.get(&child) else {
		return true;
	};

	doc.block(child).is_some_and(|block| {
		schema.block(block.kind()).content != schema.block(target.kind).content
	})
}

fn is_container_block(doc: &Document, block_id: BlockId, schema: &Schema) -> bool {
	doc.block(block_id)
		.is_some_and(|block| matches!(schema.block(block.kind()).content, ContentKind::Blocks(_)))
}

fn reconcile_level(
	crdt: &CrdtDoc,
	txn: &mut Transaction<'_>,
	parent: Option<BlockId>,
	desired_order: &[BlockId],
	desired: &FxHashMap<BlockId, DesiredBlock>,
	schema: &Schema,
) -> Result<(), CollabError> {
	for (target_idx, &block_id) in desired_order.iter().enumerate() {
		let spec = &desired[&block_id];

		if txn.doc().block(block_id).is_none() {
			insert_new_block(crdt, txn, parent, target_idx, spec, desired, schema)?;

			continue;
		}

		move_block_if_needed(txn, block_id, parent, target_idx)?;
		sync_block_meta(crdt, spec.crdt_id, block_id, schema, txn)?;

		match schema.block(spec.kind).content {
			ContentKind::Inline => sync_block_inline(crdt, spec.crdt_id, block_id, schema, txn)?,
			ContentKind::Blocks(_) => {
				reconcile_level(crdt, txn, Some(block_id), &spec.children, desired, schema)?;
			}
			ContentKind::Leaf => {}
		}
	}

	Ok(())
}

/// Insert a newly appearing block; new containers are inserted empty first and
/// reconciled recursively so existing blocks moved into them don't collide.
fn insert_new_block(
	crdt: &CrdtDoc,
	txn: &mut Transaction<'_>,
	parent: Option<BlockId>,
	target_idx: usize,
	spec: &DesiredBlock,
	desired: &FxHashMap<BlockId, DesiredBlock>,
	schema: &Schema,
) -> Result<(), CollabError> {
	if matches!(schema.block(spec.kind).content, ContentKind::Blocks(_)) {
		let attrs = crdt
			.tree()
			.get(spec.crdt_id)
			.map_or_else(canvist_model::Attrs::new, read_block_attrs);
		let shell = BlockTree::container(spec.block_id, spec.kind, Vec::new()).with_attrs(attrs);
		txn.insert_blocks(parent, target_idx, vec![shell])?;

		return reconcile_level(
			crdt,
			txn,
			Some(spec.block_id),
			&spec.children,
			desired,
			schema,
		);
	}

	let tree = build_single_desired_tree(crdt, spec, desired, schema);
	txn.insert_blocks(parent, target_idx, vec![tree])?;

	Ok(())
}

fn move_block_if_needed(
	txn: &mut Transaction<'_>,
	block_id: BlockId,
	target_parent: Option<BlockId>,
	target_idx: usize,
) -> Result<(), CollabError> {
	let cur_parent = txn
		.doc()
		.block(block_id)
		.and_then(canvist_model::Block::parent);
	let cur_index = txn.doc().index_in_parent(block_id);

	if (cur_parent != target_parent || cur_index != Some(target_idx))
		&& let Some(from_idx) = cur_index
	{
		txn.move_blocks((cur_parent, from_idx, 1), (target_parent, target_idx))?;
	}

	Ok(())
}

fn build_single_desired_tree(
	crdt: &CrdtDoc,
	spec: &DesiredBlock,
	desired: &FxHashMap<BlockId, DesiredBlock>,
	schema: &Schema,
) -> BlockTree {
	let attrs = crdt
		.tree()
		.get(spec.crdt_id)
		.map_or_else(canvist_model::Attrs::new, read_block_attrs);

	match schema.block(spec.kind).content {
		ContentKind::Inline => {
			let inline = read_block_inline(crdt, spec.crdt_id, schema);

			BlockTree::text(spec.block_id, spec.kind, inline).with_attrs(attrs)
		}
		ContentKind::Blocks(_) => {
			let children = spec
				.children
				.iter()
				.map(|child_id| {
					build_single_desired_tree(crdt, &desired[child_id], desired, schema)
				})
				.collect();

			BlockTree::container(spec.block_id, spec.kind, children).with_attrs(attrs)
		}
		ContentKind::Leaf => BlockTree::leaf(spec.block_id, spec.kind).with_attrs(attrs),
	}
}
