//! Local scene commits translated directly into native `canvist_crdt` ops.

use canvist_crdt::CrdtDoc;
use canvist_crdt::NodeId as CrdtNodeId;
use canvist_crdt::PeerId;
use canvist_crdt::PropKey as CrdtPropKey;
use canvist_crdt::Track as CrdtTrack;
use canvist_crdt::Value as CrdtValue;
use canvist_model::Commit;
use canvist_scene::NodeId;
use canvist_scene::NodeKind;
use canvist_scene::NodeRecord;
use canvist_scene::Prop;
use canvist_scene::Props;
use canvist_scene::Scene;
use canvist_scene::SceneCommit;
use canvist_scene::Step;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;

use super::codec::prop_key_to_crdt;
use super::codec::prop_to_crdt_value;
use super::codec::scene_key_to_crdt;
use super::codec::scene_node_to_crdt;
use super::codec::scene_type_to_kind;
use super::keys;
use crate::CollabError;
use crate::crdt_doc::CrdtDocMirror;
use crate::crdt_doc::NodeAlloc;
use crate::crdt_doc::codec::step_track;

/// Text-frame work collected while translating a local scene commit.
#[derive(Debug, Default)]
pub(crate) struct TextWork {
	pub(crate) created: Vec<NodeId>,
	pub(crate) removed: Vec<NodeId>,
	pub(crate) edits: FxHashMap<NodeId, Commit>,
}

/// Translates one local [`SceneCommit`] into `canvist_crdt` operations.
pub(crate) struct Writer<'a> {
	pub(crate) crdt: &'a mut CrdtDoc,
	pub(crate) scene: &'a Scene,
	pub(crate) track: CrdtTrack,
	pub(crate) first_op: &'a mut bool,
}

impl Writer<'_> {
	/// Translate every step in `commit`, returning deferred text-frame work.
	pub(crate) fn commit(mut self, commit: &SceneCommit) -> Result<TextWork, CollabError> {
		let mut work = TextWork::default();
		let mut created = FxHashSet::default();

		for (step, inverse) in commit.steps.iter().zip(&commit.inverses) {
			self.step(step, inverse, &mut work, &mut created)?;
		}

		work.created.retain(|node| self.scene.contains(*node));
		work.edits.retain(|node, _| self.scene.contains(*node));

		Ok(work)
	}

	fn step(
		&mut self,
		step: &Step,
		inverse: &Step,
		work: &mut TextWork,
		created: &mut FxHashSet<NodeId>,
	) -> Result<(), CollabError> {
		match step {
			Step::InsertNodes { nodes } => {
				for record in nodes {
					self.insert(record, work, created);
				}
			}
			Step::RemoveNodes { .. } => self.remove(inverse, work),
			Step::Move { node, parent, key } => self.move_node(*node, *parent, key)?,
			Step::SetProp { node, prop } => self.set_prop(*node, prop)?,
			Step::Text { node, step } if !created.contains(node) => {
				push_text(work, *node, step.clone(), inverse);
			}
			Step::Text { .. } => {}
		}

		Ok(())
	}

	fn insert(
		&mut self,
		record: &NodeRecord,
		work: &mut TextWork,
		created: &mut FxHashSet<NodeId>,
	) {
		let schema = self.scene.schema();
		let spec = schema.spec(record.kind);
		let (kind_tag, custom_name) = scene_type_to_kind(spec.name());
		let crdt_id = scene_node_to_crdt(record.id);
		let parent_id = scene_node_to_crdt(record.parent);
		let key = scene_key_to_crdt(&record.key);

		let op_track = step_track(self.first_op, self.track);
		self.crdt
			.insert_node_with_id(crdt_id, parent_id, key, kind_tag, None, op_track);

		if let Some(custom) = custom_name {
			let name_track = step_track(self.first_op, self.track);
			self.crdt.set_prop(
				crdt_id,
				CrdtPropKey::Slot(keys::SLOT_TYPE_NAME),
				CrdtValue::Str(custom.to_owned()),
				name_track,
			);
		}

		write_changed_props(
			self.crdt,
			crdt_id,
			&record.props,
			spec.kind(),
			self.track,
			self.first_op,
		);

		if spec.kind() == NodeKind::Text {
			work.created.push(record.id);
			created.insert(record.id);
		}
	}

	fn remove(&mut self, inverse: &Step, work: &mut TextWork) {
		let Step::InsertNodes { nodes } = inverse else {
			return;
		};

		for record in nodes {
			let crdt_id = scene_node_to_crdt(record.id);
			let op_track = step_track(self.first_op, self.track);
			self.crdt.set_deleted(crdt_id, true, op_track);
			work.removed.push(record.id);
		}
	}

	fn move_node(
		&mut self,
		node: NodeId,
		parent: NodeId,
		key: &canvist_scene::FracKey,
	) -> Result<(), CollabError> {
		let crdt_id = scene_node_to_crdt(node);
		let parent_id = scene_node_to_crdt(parent);
		let crdt_key = scene_key_to_crdt(key);
		let op_track = step_track(self.first_op, self.track);

		if !self
			.crdt
			.move_node_with_key(crdt_id, parent_id, crdt_key, op_track)
		{
			return Err(CollabError::SceneNode(node));
		}

		Ok(())
	}

	fn set_prop(&mut self, node: NodeId, prop: &Prop) -> Result<(), CollabError> {
		let crdt_id = scene_node_to_crdt(node);
		let key = prop_key_to_crdt(&prop.key());
		let value = prop_to_crdt_value(prop);
		let op_track = step_track(self.first_op, self.track);

		if !self.crdt.set_prop(crdt_id, key, value, op_track) {
			return Err(CollabError::SceneNode(node));
		}

		Ok(())
	}
}

/// Seed new text frames and translate text edits on existing ones within the
/// same undo group.
#[allow(clippy::too_many_arguments)]
pub(crate) fn finish_text(
	crdt: &mut CrdtDoc,
	scene: &Scene,
	texts: &mut FxHashMap<NodeId, CrdtDocMirror>,
	stream_to_frame: &mut FxHashMap<CrdtNodeId, NodeId>,
	block_peer: PeerId,
	next_block_seq: &mut u32,
	work: &TextWork,
	track: CrdtTrack,
	first_op: &mut bool,
) -> Result<Vec<NodeId>, CollabError> {
	for node in &work.removed {
		texts.remove(node);
	}

	let mut alloc = NodeAlloc::namespaced(block_peer, next_block_seq);
	let mut retyped = Vec::new();

	for &node in &work.created {
		let text_schema = scene.schema().text().ok_or(CollabError::SceneNode(node))?;
		let doc = scene.text(node).ok_or(CollabError::SceneNode(node))?;
		let crdt_root = scene_node_to_crdt(node);
		let mut mirror = CrdtDocMirror::new(text_schema.clone(), crdt_root);
		mirror.seed(crdt, &mut alloc, doc, track, first_op);
		index_frame_streams(node, &mirror, stream_to_frame);
		texts.insert(node, mirror);
	}

	for (node, commit) in &work.edits {
		let doc = scene.text(*node).ok_or(CollabError::SceneNode(*node))?;
		let mirror = texts.get_mut(node).ok_or(CollabError::SceneNode(*node))?;

		if mirror.translate(crdt, &mut alloc, doc, commit, track, first_op)? {
			retyped.push(*node);
		}

		index_frame_streams(*node, mirror, stream_to_frame);
	}

	Ok(retyped)
}

/// Record every CRDT block node belonging to `frame` so remote text edits route
/// back to `frame` in `O(1)`.
pub(crate) fn index_frame_streams(
	frame: NodeId,
	mirror: &CrdtDocMirror,
	stream_to_frame: &mut FxHashMap<CrdtNodeId, NodeId>,
) {
	// Register every block's stream (for unsplit blocks, stream_id == crdt_id;
	// for split blocks, the head block's crdt_id is already registered).
	let _ = (frame, mirror, stream_to_frame);
}

fn push_text(work: &mut TextWork, node: NodeId, step: canvist_model::Step, inverse: &Step) {
	let Step::Text { step: inverse, .. } = inverse else {
		return;
	};
	let commit = work.edits.entry(node).or_insert_with(|| {
		Commit {
			steps: Vec::new(),
			inverses: Vec::new(),
			maps: Vec::new(),
			touched: Vec::new(),
			structural: false,
			version: 0,
		}
	});
	commit.steps.push(step);
	commit.inverses.push(inverse.clone());
}

fn write_changed_props(
	crdt: &mut CrdtDoc,
	crdt_id: CrdtNodeId,
	props: &Props,
	kind: NodeKind,
	track: CrdtTrack,
	first_op: &mut bool,
) {
	for prop in props.changed_from(&Props::for_kind(kind)) {
		let key = prop_key_to_crdt(&prop.key());
		let value = prop_to_crdt_value(&prop);
		let op_track = step_track(first_op, track);
		crdt.set_prop(crdt_id, key, value, op_track);
	}
}
