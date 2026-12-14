//! Incremental `O(log siblings)` structural reconciliation for single-block
//! remote splits, inserts, and deletions.
//!
//! Multi-node structural batches, moves, retypes, non-empty container
//! deletions, and schema-rejected blocks fall back to full
//! [`super::reconcile::reconcile_structural`].

use canvist_crdt::ChangeSet;
use canvist_crdt::CrdtDoc;
use canvist_crdt::NodeId as CrdtNodeId;
use canvist_crdt::PropKey as CrdtPropKey;
use canvist_model::BlockId;
use canvist_model::BlockTree;
use canvist_model::BlockTypeId;
use canvist_model::Commit;
use canvist_model::ContentKind;
use canvist_model::Document;
use canvist_model::Schema;

use super::BlockMap;
use super::codec::SLOT_BLOCK_TYPE;
use super::codec::crdt_node_block_id;
use super::codec::read_block_attrs;
use super::inline::read_block_inline_node;
use super::reconcile::read_node_block_type;
use super::reconcile::reconcile_props_and_streams;
use crate::CollabError;
use crate::MAX_BLOCK_DEPTH;

/// Attempt to reconcile a single-node structural [`ChangeSet`] (split, insert,
/// or delete) incrementally without scanning the CRDT tree or rebuilding
/// `block_map`.
#[inline(never)]
pub(super) fn try_reconcile_structural_incremental(
	crdt: &CrdtDoc,
	root_parent: CrdtNodeId,
	block_map: &mut BlockMap,
	schema: &Schema,
	doc: &mut Document,
	changes: &ChangeSet,
) -> Result<Option<Commit>, CollabError> {
	let Some(crdt_id) = single_structural_target(changes) else {
		return Ok(None);
	};

	if let Some(block_id) = block_map.block_of(crdt_id) {
		return try_reconcile_delete(crdt, block_map, schema, doc, changes, crdt_id, block_id);
	}

	try_reconcile_insert(crdt, root_parent, block_map, schema, doc, changes, crdt_id)
}

fn single_structural_target(changes: &ChangeSet) -> Option<CrdtNodeId> {
	let mut target: Option<CrdtNodeId> = None;

	for &node_id in &changes.nodes {
		if target.is_some_and(|existing| existing != node_id) {
			return None;
		}

		target = Some(node_id);
	}

	for (node_id, key) in &changes.props {
		if *key != CrdtPropKey::Slot(SLOT_BLOCK_TYPE) {
			continue;
		}

		if target.is_some_and(|existing| existing != *node_id) {
			return None;
		}

		target = Some(*node_id);
	}

	target
}

fn try_reconcile_delete(
	crdt: &CrdtDoc,
	block_map: &mut BlockMap,
	schema: &Schema,
	doc: &mut Document,
	changes: &ChangeSet,
	crdt_id: CrdtNodeId,
	block_id: BlockId,
) -> Result<Option<Commit>, CollabError> {
	let node = crdt.tree().get(crdt_id);

	if !node.is_none_or(|item| item.deleted.value) || !doc.children(Some(block_id)).is_empty() {
		return Ok(None);
	}

	let parent = doc.block(block_id).and_then(canvist_model::Block::parent);
	let Some(index) = doc.index_in_parent(block_id) else {
		return Ok(None);
	};
	let extra_stream = node.and_then(|item| item.stream);

	let mut txn = doc.transaction();
	txn.remove_blocks(parent, index, 1)?;
	block_map.unregister(block_id);
	reconcile_props_and_streams(
		crdt,
		block_map,
		schema,
		changes,
		extra_stream,
		None,
		&mut txn,
	)?;

	Ok(Some(txn.commit()))
}

fn try_reconcile_insert(
	crdt: &CrdtDoc,
	root_parent: CrdtNodeId,
	block_map: &mut BlockMap,
	schema: &Schema,
	doc: &mut Document,
	changes: &ChangeSet,
	crdt_id: CrdtNodeId,
) -> Result<Option<Commit>, CollabError> {
	let Some(node) = crdt.tree().get(crdt_id) else {
		return Ok(None);
	};

	if node.deleted.value || crdt.tree().child_count(crdt_id) > 0 {
		return Ok(None);
	}

	let Some((doc_parent, parent_kind)) =
		mapped_parent_within_depth(root_parent, block_map, doc, node.parent)
	else {
		return Ok(None);
	};
	let Some(kind) = read_node_block_type(node, schema) else {
		return Ok(None);
	};
	let Some(block_id) = crdt_node_block_id(node) else {
		return Ok(None);
	};

	if !schema.allows_child(parent_kind, kind) || doc.block(block_id).is_some() {
		return Ok(None);
	}

	let Some(target_idx) = insert_index_for(crdt, block_map, doc, doc_parent, crdt_id) else {
		return Ok(None);
	};

	let attrs = read_block_attrs(node);
	let (tree, stream_id) = match schema.block(kind).content {
		ContentKind::Inline => {
			let Some(stream_id) = node.stream else {
				return Ok(None);
			};

			(
				BlockTree::text(block_id, kind, read_block_inline_node(crdt, node, schema))
					.with_attrs(attrs),
				Some(stream_id),
			)
		}
		ContentKind::Blocks(_) => {
			(
				BlockTree::container(block_id, kind, Vec::new()).with_attrs(attrs),
				None,
			)
		}
		ContentKind::Leaf => (BlockTree::leaf(block_id, kind).with_attrs(attrs), None),
	};

	let mut txn = doc.transaction();
	txn.insert_blocks(doc_parent, target_idx, vec![tree])?;
	block_map.register(block_id, crdt_id, stream_id);
	reconcile_props_and_streams(
		crdt,
		block_map,
		schema,
		changes,
		stream_id,
		Some(block_id),
		&mut txn,
	)?;

	Ok(Some(txn.commit()))
}

fn mapped_parent_within_depth(
	root_parent: CrdtNodeId,
	block_map: &BlockMap,
	doc: &Document,
	crdt_parent: CrdtNodeId,
) -> Option<(Option<BlockId>, Option<BlockTypeId>)> {
	if crdt_parent == root_parent {
		return Some((None, None));
	}

	let parent_block = block_map.block_of(crdt_parent)?;
	let block = doc.block(parent_block)?;
	let mut depth = 2usize;
	let mut ancestor = block.parent();

	while let Some(id) = ancestor {
		depth += 1;

		if depth > MAX_BLOCK_DEPTH {
			return None;
		}

		ancestor = doc.block(id)?.parent();
	}

	Some((Some(parent_block), Some(block.kind())))
}

fn insert_index_for(
	crdt: &CrdtDoc,
	block_map: &BlockMap,
	doc: &Document,
	doc_parent: Option<BlockId>,
	crdt_id: CrdtNodeId,
) -> Option<usize> {
	let Some(prev_crdt) = crdt.tree().prev_sibling(crdt_id) else {
		return Some(0);
	};
	let prev_block = block_map.block_of(prev_crdt)?;

	if doc.block(prev_block)?.parent() != doc_parent {
		return None;
	}

	Some(doc.index_in_parent(prev_block)? + 1)
}
