//! Step implementations. Each validates fully before mutating, so a failed
//! step leaves the scene unchanged.

use std::sync::Arc;

use canvist_model::Document;
use canvist_model::Schema;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;

use super::InternalApplied;
use super::Step;
use super::Touched;
use crate::FracKey;
use crate::MAX_SCENE_DEPTH;
use crate::Node;
use crate::NodeId;
use crate::NodeKind;
use crate::NodeRecord;
use crate::NodeTypeId;
use crate::Prop;
use crate::Props;
use crate::Scene;
use crate::SceneError;
use crate::scene::TextSlot;

pub(super) fn insert_nodes_direct(
	scene: &mut Scene,
	records: Vec<NodeRecord>,
) -> Result<(), SceneError> {
	let (texts, inserted) = validate_inserts(scene, &records)?;
	scene.bump_version();
	let rev = scene.version();
	scene.nodes.reserve(records.len());

	for (record, text) in records.into_iter().zip(texts) {
		let id = record.id;
		let level = inserted[&id].1;
		scene.observe_id(id);
		scene.nodes.insert(
			id,
			Node {
				id,
				kind: record.kind,
				level,
				parent: record.parent,
				key: record.key,
				props: record.props,
				rev,
			},
		);
		scene.link(id);

		if let Some(text) = text {
			scene.texts.insert(id, TextSlot::Owned(text));
		}
	}

	Ok(())
}

pub(super) fn insert_nodes(
	scene: &mut Scene,
	mut records: Vec<NodeRecord>,
) -> Result<InternalApplied, SceneError> {
	if records.len() == 1 {
		let Some(record) = records.pop() else {
			unreachable!("checked len == 1");
		};

		return insert_single(scene, record);
	}

	// A bulk load is not the common path; it keeps the batch bookkeeping the
	// single-node path skips. The insertion loop reads each record's final
	// level from the batch map `validate_inserts` returns.
	let (texts, inserted) = validate_inserts(scene, &records)?;
	let batch: FxHashSet<NodeId> = records.iter().map(|record| record.id).collect();
	let mut roots = Vec::new();
	let mut touched = Vec::with_capacity(records.len() + 1);
	scene.nodes.reserve(records.len());

	for (record, text) in records.into_iter().zip(texts) {
		if !batch.contains(&record.parent) {
			roots.push(record.id);
			push_parent(&mut touched, record.parent);
		}

		touched.push(record.id);
		let level = inserted[&record.id].1;
		insert_one(scene, record, level, text);
	}

	Ok(InternalApplied {
		inverse: Step::RemoveNodes { ids: roots },
		touched: Touched::Many(touched),
		structural: !batch.is_empty(),
	})
}

/// Fast path for a one-node insert: avoids allocating batch maps when
/// `Transaction::insert` inserts a single node.
fn insert_single(scene: &mut Scene, record: NodeRecord) -> Result<InternalApplied, SceneError> {
	if scene.contains(record.id) || record.id.is_root() {
		return Err(SceneError::DuplicateNode(record.id));
	}

	let (parent_kind, parent_level) = parent_in_scene(scene, record.parent)?;
	check_accepts(scene, parent_kind, record.kind)?;
	let level = parent_level + 1;

	if usize::from(level) > MAX_SCENE_DEPTH {
		return Err(SceneError::TooDeep(record.id));
	}

	let kind = scene.schema().spec(record.kind).kind();
	check_props(record.id, &record.props, kind)?;
	let text = build_text(scene, &record, kind)?;

	let id = record.id;
	let parent = record.parent;
	let touched = if parent.is_root() {
		Touched::One(id)
	} else {
		Touched::Two([parent, id])
	};
	insert_one(scene, record, level, text);

	Ok(InternalApplied {
		inverse: Step::RemoveNodes { ids: vec![id] },
		touched,
		structural: true,
	})
}

/// The one mutation every insert path shares, and the hottest loop in the
/// crate: a second caller must never turn it into an out-of-line call inside
/// the batch loop, so it is always inlined.
#[allow(clippy::inline_always)]
#[inline(always)]
fn insert_one(scene: &mut Scene, record: NodeRecord, level: u16, text: Option<Document>) {
	let id = record.id;
	scene.observe_id(id);
	scene.nodes.insert(
		id,
		Node {
			id,
			kind: record.kind,
			level,
			parent: record.parent,
			key: record.key,
			props: record.props,
			rev: 0,
		},
	);
	scene.link(id);

	if let Some(text) = text {
		scene.texts.insert(id, TextSlot::Owned(text));
	}
}

/// The batch bookkeeping of [`validate_inserts`]: every record's kind and
/// final level, keyed by the record's id.
type BatchLevels = FxHashMap<NodeId, (NodeTypeId, u16)>;

/// Check every record and build text frames' documents, before anything
/// changes. Returns the built documents and the batch map that holds each
/// record's kind and final level; the insertion loop reads the levels from
/// it in record order.
fn validate_inserts(
	scene: &Scene,
	records: &[NodeRecord],
) -> Result<(Vec<Option<Document>>, BatchLevels), SceneError> {
	let mut inserted: BatchLevels =
		FxHashMap::with_capacity_and_hasher(records.len(), rustc_hash::FxBuildHasher);
	let mut texts = Vec::with_capacity(records.len());

	for record in records {
		if scene.contains(record.id) || record.id.is_root() || inserted.contains_key(&record.id) {
			return Err(SceneError::DuplicateNode(record.id));
		}

		let (parent_kind, parent_level) = parent_info(scene, &inserted, record.parent)?;
		check_accepts(scene, parent_kind, record.kind)?;
		let level = parent_level + 1;

		if usize::from(level) > MAX_SCENE_DEPTH {
			return Err(SceneError::TooDeep(record.id));
		}

		let kind = scene.schema().spec(record.kind).kind();
		check_props(record.id, &record.props, kind)?;
		texts.push(build_text(scene, record, kind)?);
		inserted.insert(record.id, (record.kind, level));
	}

	Ok((texts, inserted))
}

#[inline]
fn parent_in_scene(scene: &Scene, parent: NodeId) -> Result<(Option<NodeTypeId>, u16), SceneError> {
	if parent.is_root() {
		return Ok((None, 0));
	}

	let target = scene.node(parent).ok_or(SceneError::UnknownNode(parent))?;
	Ok((Some(target.kind), target.level))
}

#[inline]
fn parent_info(
	scene: &Scene,
	inserted: &BatchLevels,
	parent: NodeId,
) -> Result<(Option<NodeTypeId>, u16), SceneError> {
	if parent.is_root() {
		return Ok((None, 0));
	}

	if let Some(&(kind, level)) = inserted.get(&parent) {
		return Ok((Some(kind), level));
	}

	parent_in_scene(scene, parent)
}

/// Refuse moves that would push `id` or any descendant past [`MAX_SCENE_DEPTH`].
/// Moving to the same or a shallower level can never deepen the subtree.
#[inline]
fn check_move_depth(
	scene: &Scene,
	id: NodeId,
	old_level: u16,
	new_level: u16,
) -> Result<(), SceneError> {
	let target_level = usize::from(new_level);

	if target_level > MAX_SCENE_DEPTH {
		return Err(SceneError::TooDeep(id));
	}

	if new_level <= old_level {
		return Ok(());
	}

	let children = scene.children(id);

	if children.is_empty() {
		return Ok(());
	}

	let budget = MAX_SCENE_DEPTH - target_level;

	if subtree_exceeds_depth(scene, children, budget) {
		return Err(SceneError::TooDeep(id));
	}

	Ok(())
}

/// Whether a non-empty subtree whose direct children are `children` reaches
/// more than `max_depth` levels below its root. Walks with a fixed stack of
/// child slices, so it never allocates and never recurses on the call stack.
#[inline(never)]
fn subtree_exceeds_depth(scene: &Scene, children: &[NodeId], max_depth: usize) -> bool {
	if max_depth == 0 {
		return true;
	}

	let mut stack: [&[NodeId]; MAX_SCENE_DEPTH] = [&[]; MAX_SCENE_DEPTH];
	stack[0] = children;
	let mut depth = 1usize;

	while depth > 0 {
		let Some((&child, rest)) = stack[depth - 1].split_first() else {
			depth -= 1;
			continue;
		};
		stack[depth - 1] = rest;

		let grandchildren = scene.children(child);

		if grandchildren.is_empty() {
			continue;
		}

		// `child` sits at `depth` below the moved root, so `grandchildren`
		// sit at `depth + 1`. Checking before pushing also bounds `depth`
		// strictly below `max_depth < MAX_SCENE_DEPTH`.
		if depth >= max_depth {
			return true;
		}

		stack[depth] = grandchildren;
		depth += 1;
	}

	false
}

/// Update the cached level of every descendant of a moved subtree whose direct
/// children are non-empty and whose root now sits at `root_level`.
#[inline(never)]
fn set_descendant_levels(scene: &mut Scene, root: NodeId, root_level: u16) {
	let Some(first) = scene.children.get(&root).filter(|list| !list.is_empty()) else {
		return;
	};

	let children = &scene.children;
	let nodes = &mut scene.nodes;
	let mut stack: [&[NodeId]; MAX_SCENE_DEPTH] = [&[]; MAX_SCENE_DEPTH];
	stack[0] = first.as_slice();
	let mut depth = 1usize;

	while depth > 0 {
		let Some((&child, rest)) = stack[depth - 1].split_first() else {
			depth -= 1;
			continue;
		};
		stack[depth - 1] = rest;

		if let Some(node) = nodes.get_mut(&child) {
			node.level = root_level + depth as u16;
		}

		if let Some(grandchildren) = children.get(&child).filter(|list| !list.is_empty()) {
			debug_assert!(depth < MAX_SCENE_DEPTH);
			stack[depth] = grandchildren.as_slice();
			depth += 1;
		}
	}
}

fn check_accepts(
	scene: &Scene,
	parent: Option<NodeTypeId>,
	child: NodeTypeId,
) -> Result<(), SceneError> {
	let schema = scene.schema();

	if schema.accepts(parent, child) {
		return Ok(());
	}

	Err(SceneError::NotAccepted {
		parent: parent.map_or_else(
			|| "the root".to_owned(),
			|kind| format!("a `{}`", schema.spec(kind).name()),
		),
		child: schema.spec(child).name().to_owned(),
	})
}

fn build_text(
	scene: &Scene,
	record: &NodeRecord,
	kind: NodeKind,
) -> Result<Option<Document>, SceneError> {
	if kind != NodeKind::Text {
		return match record.text {
			Some(_) => Err(SceneError::NotText(record.id)),
			None => Ok(None),
		};
	}

	let schema = scene
		.schema()
		.text()
		.ok_or(SceneError::NotText(record.id))?;
	text_document(schema, scene.client(), record).map(Some)
}

fn text_document(
	schema: &Arc<Schema>,
	client: u32,
	record: &NodeRecord,
) -> Result<Document, SceneError> {
	let Some(blocks) = &record.text else {
		return Ok(Document::new(schema.clone(), client));
	};

	let mut doc = Document::empty(schema.clone(), client);
	doc.apply_steps([canvist_model::Step::InsertBlocks {
		parent: None,
		index: 0,
		blocks: blocks.clone(),
	}])
	.map_err(|source| {
		SceneError::Text {
			node: record.id,
			source,
		}
	})?;

	Ok(doc)
}

pub(super) fn remove_nodes(
	scene: &mut Scene,
	ids: &[NodeId],
) -> Result<InternalApplied, SceneError> {
	if let [id] = *ids {
		if id.is_root() {
			return Err(SceneError::Root);
		}

		if scene.children(id).is_empty() {
			let record = record_of(scene, id)?;
			let parent = record.parent;
			scene.unlink(id);
			scene.nodes.remove(&id);
			scene.children.remove(&id);
			scene.texts.remove(&id);

			let touched = if parent.is_root() {
				Touched::Empty
			} else {
				Touched::One(parent)
			};

			return Ok(InternalApplied {
				inverse: Step::InsertNodes {
					nodes: vec![record],
				},
				touched,
				structural: true,
			});
		}
	}

	for &id in ids {
		check_editable(scene, id)?;
	}

	let roots = scene.roots_of(ids);
	let records = roots
		.iter()
		.flat_map(|&root| scene.subtree(root))
		.map(|id| record_of(scene, id))
		.collect::<Result<Vec<_>, _>>()?;
	let mut touched = Vec::new();

	for &root in &roots {
		push_parent(&mut touched, scene.nodes[&root].parent);
		scene.unlink(root);
	}

	for record in &records {
		scene.nodes.remove(&record.id);
		scene.children.remove(&record.id);
		scene.texts.remove(&record.id);
	}

	Ok(InternalApplied {
		inverse: Step::InsertNodes { nodes: records },
		touched: Touched::Many(touched),
		structural: !roots.is_empty(),
	})
}

/// A record that re-inserts `id` exactly as it is.
fn record_of(scene: &Scene, id: NodeId) -> Result<NodeRecord, SceneError> {
	let node = scene.node(id).ok_or(SceneError::UnknownNode(id))?;
	let text = match scene.texts.get(&id) {
		None => None,
		Some(TextSlot::Lent) => return Err(SceneError::TextLent(id)),
		Some(TextSlot::Owned(doc)) => {
			Some(
				doc.children(None)
					.iter()
					.filter_map(|&block| doc.tree(block))
					.collect(),
			)
		}
	};

	Ok(NodeRecord {
		id,
		kind: node.kind,
		parent: node.parent,
		key: node.key.clone(),
		props: node.props.clone(),
		text,
	})
}

pub(super) fn move_node(
	scene: &mut Scene,
	id: NodeId,
	parent: NodeId,
	key: FracKey,
) -> Result<InternalApplied, SceneError> {
	if id.is_root() {
		return Err(SceneError::Root);
	}

	let Some(node) = scene.node(id) else {
		return Err(SceneError::UnknownNode(id));
	};
	let kind = node.kind;
	let old_parent = node.parent;
	let old_level = node.level;

	if parent == old_parent {
		return reorder_in_parent(scene, id, old_parent, key);
	}

	let (parent_kind, parent_level) = parent_in_scene(scene, parent)?;

	if parent == id || (old_level < parent_level && scene.is_ancestor(id, parent)) {
		return Err(SceneError::Cycle(id));
	}

	check_accepts(scene, parent_kind, kind)?;
	let new_level = parent_level + 1;
	check_move_depth(scene, id, old_level, new_level)?;

	scene.unlink(id);
	let node = scene
		.nodes
		.get_mut(&id)
		.ok_or(SceneError::UnknownNode(id))?;
	node.parent = parent;
	node.level = new_level;
	let old_key = std::mem::replace(&mut node.key, key);
	scene.link(id);

	if new_level != old_level && !scene.children(id).is_empty() {
		set_descendant_levels(scene, id, new_level);
	}

	let mut touched = vec![id];
	push_parent(&mut touched, old_parent);
	push_parent(&mut touched, parent);

	Ok(InternalApplied {
		inverse: Step::Move {
			node: id,
			parent: old_parent,
			key: old_key,
		},
		touched: Touched::Many(touched),
		structural: true,
	})
}

fn reorder_in_parent(
	scene: &mut Scene,
	id: NodeId,
	parent: NodeId,
	key: FracKey,
) -> Result<InternalApplied, SceneError> {
	scene.unlink(id);
	let node = scene
		.nodes
		.get_mut(&id)
		.ok_or(SceneError::UnknownNode(id))?;
	let old_key = std::mem::replace(&mut node.key, key);
	scene.link(id);

	let touched = if parent.is_root() {
		Touched::One(id)
	} else {
		Touched::Two([id, parent])
	};

	Ok(InternalApplied {
		inverse: Step::Move {
			node: id,
			parent,
			key: old_key,
		},
		touched,
		structural: true,
	})
}

pub(super) fn set_prop(
	scene: &mut Scene,
	id: NodeId,
	prop: Prop,
) -> Result<InternalApplied, SceneError> {
	if id.is_root() {
		return Err(SceneError::Root);
	}

	let node = scene
		.nodes
		.get_mut(&id)
		.ok_or(SceneError::UnknownNode(id))?;
	let kind = scene.schema.spec(node.kind).kind();
	check_prop(id, &prop, kind)?;
	let previous = node.props.set(prop);

	Ok(InternalApplied {
		inverse: Step::SetProp {
			node: id,
			prop: previous,
		},
		touched: Touched::One(id),
		structural: false,
	})
}

pub(super) fn text(
	scene: &mut Scene,
	id: NodeId,
	step: canvist_model::Step,
) -> Result<InternalApplied, SceneError> {
	check_editable(scene, id)?;
	let doc = match scene.texts.get_mut(&id) {
		Some(TextSlot::Owned(doc)) => doc,
		Some(TextSlot::Lent) => return Err(SceneError::TextLent(id)),
		None => return Err(SceneError::NotText(id)),
	};
	let applied = step
		.apply(doc)
		.map_err(|source| SceneError::Text { node: id, source })?;

	Ok(InternalApplied {
		inverse: Step::Text {
			node: id,
			step: applied.inverse,
		},
		touched: Touched::One(id),
		structural: false,
	})
}

pub(super) fn text_ref(
	scene: &mut Scene,
	id: NodeId,
	step: &canvist_model::Step,
) -> Result<InternalApplied, SceneError> {
	check_editable(scene, id)?;
	let doc = match scene.texts.get_mut(&id) {
		Some(TextSlot::Owned(doc)) => doc,
		Some(TextSlot::Lent) => return Err(SceneError::TextLent(id)),
		None => return Err(SceneError::NotText(id)),
	};
	let applied = step
		.apply_ref(doc)
		.map_err(|source| SceneError::Text { node: id, source })?;

	Ok(InternalApplied {
		inverse: Step::Text {
			node: id,
			step: applied.inverse,
		},
		touched: Touched::One(id),
		structural: false,
	})
}

fn check_editable(scene: &Scene, id: NodeId) -> Result<(), SceneError> {
	if id.is_root() {
		return Err(SceneError::Root);
	}

	if !scene.contains(id) {
		return Err(SceneError::UnknownNode(id));
	}

	Ok(())
}

fn push_parent(touched: &mut Vec<NodeId>, parent: NodeId) {
	if !parent.is_root() && !touched.contains(&parent) {
		touched.push(parent);
	}
}

/// Check a whole set of props against the node's kind.
fn check_props(node: NodeId, props: &Props, kind: NodeKind) -> Result<(), SceneError> {
	match props.invalid_key(kind) {
		None => Ok(()),
		Some(key) => {
			Err(SceneError::InvalidProp {
				node,
				key: key.to_string(),
				reason: "the value is out of range or does not fit the node's type",
			})
		}
	}
}

/// Check one property against the node's kind.
fn check_prop(node: NodeId, prop: &Prop, kind: NodeKind) -> Result<(), SceneError> {
	if !prop.is_valid() {
		return Err(invalid(node, prop, "the value is out of range"));
	}

	match prop {
		Prop::Shape(shape) if !shape.fits(kind) => {
			Err(invalid(
				node,
				prop,
				"the shape does not fit the node's type",
			))
		}
		Prop::Override(..) | Prop::ClearOverride(..) if kind != NodeKind::Instance => {
			Err(invalid(node, prop, "only instances have overrides"))
		}
		_ => Ok(()),
	}
}

fn invalid(node: NodeId, prop: &Prop, reason: &'static str) -> SceneError {
	SceneError::InvalidProp {
		node,
		key: prop.key().to_string(),
		reason,
	}
}
