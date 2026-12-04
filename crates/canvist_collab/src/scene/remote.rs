//! Incremental reconciliation from `canvist_crdt::CrdtDoc` [`ChangeSet`]s into
//! `canvist_scene::SceneCommit`s (and lent text editors).

use std::sync::Arc;

use canvist_crdt::ChangeSet;
use canvist_crdt::CrdtDoc;
use canvist_crdt::NodeId as CrdtNodeId;
use canvist_crdt::PropKey as CrdtPropKey;
use canvist_crdt::TextInsertEvent;
use canvist_model::BlockTree;
use canvist_model::Commit;
use canvist_model::Document;
use canvist_scene::FracKey;
use canvist_scene::NodeId;
use canvist_scene::NodeKind;
use canvist_scene::NodeRecord;
use canvist_scene::NodeTypeId;
use canvist_scene::Prop;
use canvist_scene::Props;
use canvist_scene::Scene;
use canvist_scene::SceneSchema;
use canvist_scene::Step;
use canvist_scene::Transaction;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;

use super::LentText;
use super::codec::crdt_key_to_prop;
use super::codec::crdt_key_to_scene;
use super::codec::crdt_to_scene_node;
use super::codec::crdt_value_to_prop;
use super::codec::is_scene_node;
use super::codec::read_scene_node_type;
use super::codec::read_scene_props;
use super::codec::scene_node_to_crdt;
use crate::CollabError;
use crate::crdt_doc::CrdtDocMirror;

/// Where a scene node sits: `(parent, key, kind, depth)`.
type Placement = (NodeId, FracKey, NodeTypeId, usize);

/// Reconciles one CRDT [`ChangeSet`] against a [`Scene`] and its embedded text
/// frame mirrors.
pub(crate) struct Reconciler<'a> {
	pub(crate) crdt: &'a CrdtDoc,
	pub(crate) schema: &'a Arc<SceneSchema>,
	pub(crate) texts: &'a mut FxHashMap<NodeId, CrdtDocMirror>,
}

/// Partitioned per-frame CRDT changes for scene nodes vs embedded text frames.
#[derive(Default)]
struct ClassifiedChanges {
	scene_nodes: FxHashSet<NodeId>,
	scene_props: FxHashMap<NodeId, Vec<CrdtPropKey>>,
	text_frames: FxHashMap<NodeId, ChangeSet>,
}

/// Planned structural changes for one scene reconciliation pass.
#[derive(Default)]
struct StructurePlan {
	inserts: Vec<NodeId>,
	placed: FxHashMap<NodeId, Placement>,
	moves: Vec<(NodeId, NodeId, FracKey, usize)>,
	rebuilt: Vec<NodeId>,
	vanished: Vec<NodeId>,
}

impl Reconciler<'_> {
	/// Reconcile `changes` into `scene`, forwarding edits on a held text frame
	/// to `lent`.
	pub(crate) fn run<'l>(
		&mut self,
		scene: &mut Scene,
		changes: ChangeSet,
		mut lent: Option<&mut (dyn LentText + 'l)>,
	) -> Result<canvist_scene::SceneCommit, CollabError> {
		if changes.is_empty() {
			return Ok(scene.transaction().commit());
		}

		// Fast path for pure remote property updates (e.g. 60-120fps canvas drags).
		if is_props_only(&changes) {
			return self.run_fast_props(scene, &changes.props, &mut lent);
		}

		let classified = self.classify(changes);
		let mut transaction = scene.transaction();
		let inserted = if classified.scene_nodes.is_empty() {
			FxHashSet::default()
		} else {
			self.reconcile_structure(&mut transaction, &classified.scene_nodes)?
		};

		self.reconcile_props(&mut transaction, &classified, &inserted)?;
		self.reconcile_text_frames(
			&mut transaction,
			&classified.text_frames,
			&inserted,
			&mut lent,
		)?;

		Ok(transaction.commit())
	}

	/// Build a complete [`Scene`] from scratch out of `self.crdt`.
	pub(crate) fn build_scene(&mut self, client: u32) -> Result<Scene, CollabError> {
		self.texts.clear();
		let mut scene = Scene::empty(self.schema.clone(), client);
		let all_scene_nodes = self.all_scene_node_ids();

		let mut transaction = scene.transaction();
		let _ = self.reconcile_structure(&mut transaction, &all_scene_nodes)?;
		let _ = transaction.commit();

		Ok(scene)
	}

	fn all_scene_node_ids(&self) -> FxHashSet<NodeId> {
		self.crdt
			.tree()
			.nodes
			.values()
			.filter(|node| is_scene_node(node))
			.filter_map(|node| crdt_to_scene_node(node.id))
			.collect()
	}

	/// Fast path for pure remote property updates: touches only the exact changed
	/// prop slots with zero tree traversal or JSON allocation.
	fn run_fast_props<'l>(
		&mut self,
		scene: &mut Scene,
		props: &[(CrdtNodeId, CrdtPropKey)],
		lent: &mut Option<&mut (dyn LentText + 'l)>,
	) -> Result<canvist_scene::SceneCommit, CollabError> {
		let mut transaction = scene.transaction();
		let mut text_prop_changes: FxHashMap<NodeId, ChangeSet> = FxHashMap::default();

		for (crdt_id, prop_key) in props {
			if let Some(scene_id) = self.scene_id_of(*crdt_id) {
				self.apply_single_scene_prop(&mut transaction, scene_id, *crdt_id, prop_key)?;

				continue;
			}

			if let Some(frame_id) = self.owning_text_frame(*crdt_id) {
				text_prop_changes
					.entry(frame_id)
					.or_default()
					.props
					.push((*crdt_id, prop_key.clone()));
			}
		}

		if !text_prop_changes.is_empty() {
			let empty = FxHashSet::default();
			self.reconcile_text_frames(&mut transaction, &text_prop_changes, &empty, lent)?;
		}

		Ok(transaction.commit())
	}

	fn scene_id_of(&self, crdt_id: CrdtNodeId) -> Option<NodeId> {
		let node = self.crdt.tree().get(crdt_id)?;

		if !is_scene_node(node) {
			return None;
		}

		crdt_to_scene_node(crdt_id)
	}

	fn apply_single_scene_prop(
		&self,
		transaction: &mut Transaction<'_>,
		scene_id: NodeId,
		crdt_id: CrdtNodeId,
		prop_key: &CrdtPropKey,
	) -> Result<(), CollabError> {
		let scene = transaction.scene();
		let (Some(node), Some(kind)) = (scene.node(scene_id), scene.kind(scene_id)) else {
			return Ok(());
		};
		let Some(scene_prop_key) = crdt_key_to_prop(prop_key) else {
			return Ok(());
		};
		let Some(desired) = self.resolve_single_prop(crdt_id, prop_key, &scene_prop_key, kind)
		else {
			return Ok(());
		};

		if desired != node.props().get(&desired.key()) {
			transaction.set(scene_id, desired)?;
		}

		Ok(())
	}

	fn resolve_single_prop(
		&self,
		crdt_id: CrdtNodeId,
		prop_key: &CrdtPropKey,
		scene_prop_key: &canvist_scene::PropKey,
		kind: NodeKind,
	) -> Option<Prop> {
		match self.crdt.prop(crdt_id, prop_key) {
			None | Some(canvist_crdt::Value::Null) => {
				Some(Props::for_kind(kind).get(scene_prop_key))
			}
			Some(crdt_val) => crdt_value_to_prop(scene_prop_key, crdt_val).filter(|p| p.fits(kind)),
		}
	}

	fn classify(&self, changes: ChangeSet) -> ClassifiedChanges {
		let mut out = ClassifiedChanges::default();

		if changes.full_sync {
			self.classify_full_sync(&mut out);

			return out;
		}

		self.classify_nodes(changes.nodes, &mut out);
		self.classify_props(changes.props, &mut out);
		self.classify_streams(changes.streams, &mut out);
		self.classify_text_inserts(changes.text_inserts, &mut out);

		out
	}

	fn classify_full_sync(&self, out: &mut ClassifiedChanges) {
		out.scene_nodes = self.all_scene_node_ids();

		for &frame_id in self.texts.keys() {
			out.text_frames.entry(frame_id).or_default().full_sync = true;
		}
	}

	fn classify_nodes(&self, nodes: Vec<CrdtNodeId>, out: &mut ClassifiedChanges) {
		for crdt_id in nodes {
			if let Some(scene_id) = self.scene_id_of(crdt_id) {
				out.scene_nodes.insert(scene_id);
				continue;
			}

			if let Some(frame_id) = self.owning_text_frame(crdt_id) {
				out.text_frames
					.entry(frame_id)
					.or_default()
					.nodes
					.push(crdt_id);
			}
		}
	}

	fn classify_props(&self, props: Vec<(CrdtNodeId, CrdtPropKey)>, out: &mut ClassifiedChanges) {
		for (crdt_id, prop_key) in props {
			if let Some(scene_id) = self.scene_id_of(crdt_id) {
				out.scene_props.entry(scene_id).or_default().push(prop_key);
				continue;
			}

			if let Some(frame_id) = self.owning_text_frame(crdt_id) {
				out.text_frames
					.entry(frame_id)
					.or_default()
					.props
					.push((crdt_id, prop_key));
			}
		}
	}

	fn classify_streams(&self, streams: Vec<CrdtNodeId>, out: &mut ClassifiedChanges) {
		for stream_id in streams {
			if let Some(frame_id) = self.owning_text_frame(stream_id) {
				out.text_frames
					.entry(frame_id)
					.or_default()
					.streams
					.push(stream_id);
			}
		}
	}

	fn classify_text_inserts(&self, inserts: Vec<TextInsertEvent>, out: &mut ClassifiedChanges) {
		for event in inserts {
			if let Some(frame_id) = self.owning_text_frame(event.stream) {
				out.text_frames
					.entry(frame_id)
					.or_default()
					.text_inserts
					.push(event);
			}
		}
	}

	/// Walk up a block node's CRDT ancestor chain to find its owning scene text frame.
	fn owning_text_frame(&self, mut crdt_id: CrdtNodeId) -> Option<NodeId> {
		let mut hops = 0usize;
		let limit = crate::MAX_BLOCK_DEPTH + 4;

		while !crdt_id.is_root() && hops < limit {
			let node = self.crdt.tree().get(crdt_id)?;

			if is_scene_node(node) {
				return crdt_to_scene_node(crdt_id);
			}

			crdt_id = node.parent;
			hops += 1;
		}

		None
	}

	/// Reconcile visibility, parent, and ordering for `dirty_nodes` and their closures.
	fn reconcile_structure(
		&mut self,
		transaction: &mut Transaction<'_>,
		dirty_nodes: &FxHashSet<NodeId>,
	) -> Result<FxHashSet<NodeId>, CollabError> {
		let plan = self.plan_structure(transaction.scene(), dirty_nodes);
		let inserted_set: FxHashSet<NodeId> = plan.inserts.iter().copied().collect();

		self.remove_nodes(transaction, &plan.rebuilt)?;
		self.apply_inserts(transaction, &plan.inserts, &plan.placed)?;
		move_all(transaction, plan.moves)?;
		self.remove_nodes(transaction, &plan.vanished)?;

		Ok(inserted_set)
	}

	fn remove_nodes(
		&mut self,
		transaction: &mut Transaction<'_>,
		ids: &[NodeId],
	) -> Result<(), CollabError> {
		if ids.is_empty() {
			return Ok(());
		}

		transaction.remove(ids)?;

		for id in ids {
			self.texts.remove(id);
		}

		Ok(())
	}

	fn plan_structure(&self, scene: &Scene, dirty_nodes: &FxHashSet<NodeId>) -> StructurePlan {
		let affected = self.collect_affected_closure(scene, dirty_nodes);
		let mut sorted: Vec<NodeId> = affected.into_iter().collect();
		canvist_crdt::sort::sort_unstable(&mut sorted);

		let mut cache: FxHashMap<NodeId, Option<Placement>> = FxHashMap::default();
		let mut plan = StructurePlan::default();

		for id in sorted {
			let desired = self.resolve_placement(id, &mut cache);
			let current = scene
				.node(id)
				.map(|node| (node.parent(), node.key().clone(), node.kind(), 0));
			classify_node_placement(&mut plan, id, desired, current);
		}

		plan
	}

	/// Compute the transitive closure of scene nodes whose visibility or parent
	/// placement may have changed after a remote delta touched `dirty`.
	fn collect_affected_closure(
		&self,
		scene: &Scene,
		dirty: &FxHashSet<NodeId>,
	) -> FxHashSet<NodeId> {
		let mut out = FxHashSet::default();
		let mut stack: Vec<NodeId> = Vec::with_capacity(dirty.len());

		for &id in dirty {
			stack.push(id);

			if scene.contains(id) {
				stack.extend(scene.subtree(id));
			}
		}

		while let Some(id) = stack.pop() {
			if !out.insert(id) {
				continue;
			}

			self.push_declared_scene_children(id, &mut stack);
		}

		out
	}

	fn push_declared_scene_children(&self, id: NodeId, stack: &mut Vec<NodeId>) {
		let crdt_id = scene_node_to_crdt(id);

		for child_crdt in self.crdt.tree().children(crdt_id) {
			if let Some(child_scene) = self.scene_id_of(child_crdt) {
				stack.push(child_scene);
			}
		}
	}

	/// Resolve whether `start` is visible in `scene` and its
	/// `(parent, key, kind, depth)` iteratively so arbitrarily deep hostile
	/// CRDT parent chains cannot overflow the call stack.
	fn resolve_placement(
		&self,
		start: NodeId,
		cache: &mut FxHashMap<NodeId, Option<Placement>>,
	) -> Option<Placement> {
		if let Some(cached) = cache.get(&start) {
			return cached.clone();
		}

		let mut chain: Vec<(NodeId, NodeId, FracKey, NodeTypeId)> = Vec::new();
		let mut current = start;
		let mut base: Option<(Option<NodeTypeId>, usize)> = None;

		loop {
			if let Some(cached) = cache.get(&current) {
				base = cached
					.as_ref()
					.map(|&(_, _, kind, depth)| (Some(kind), depth));
				break;
			}

			// Placeholder guards against any malformed cyclic snapshot.
			cache.insert(current, None);

			let Some((parent, key, kind)) = self.read_raw_placement(current) else {
				break;
			};

			chain.push((current, parent, key, kind));

			if parent.is_root() {
				base = Some((None, 0));
				break;
			}

			current = parent;
		}

		let mut parent_state = base;

		while let Some((id, parent, key, kind)) = chain.pop() {
			let resolved = parent_state.and_then(|(parent_kind, parent_depth)| {
				self.schema.accepts(parent_kind, kind).then_some((
					parent,
					key,
					kind,
					parent_depth + 1,
				))
			});
			parent_state = resolved
				.as_ref()
				.map(|&(_, _, kind, depth)| (Some(kind), depth));
			cache.insert(id, resolved);
		}

		cache.get(&start).and_then(Clone::clone)
	}

	fn read_raw_placement(&self, id: NodeId) -> Option<(NodeId, FracKey, NodeTypeId)> {
		let crdt_id = scene_node_to_crdt(id);
		let node = self.crdt.tree().get(crdt_id)?;

		if node.deleted.value || !is_scene_node(node) {
			return None;
		}

		let kind = read_scene_node_type(node, self.schema)?;
		let key = crdt_key_to_scene(&node.key)?;
		let parent = crdt_to_scene_node(node.parent)?;

		Some((parent, key, kind))
	}

	fn apply_inserts(
		&mut self,
		transaction: &mut Transaction<'_>,
		inserts: &[NodeId],
		placed: &FxHashMap<NodeId, Placement>,
	) -> Result<(), CollabError> {
		if inserts.is_empty() {
			return Ok(());
		}

		let mut order = inserts.to_vec();
		canvist_crdt::sort::sort_unstable_by_key(&mut order, |&id| {
			(placement_depth(id, placed), id)
		});
		let client = transaction.scene().client();
		let records = order
			.into_iter()
			.map(|id| self.build_record(id, &placed[&id], client))
			.collect::<Result<Vec<_>, _>>()?;

		transaction.step(Step::InsertNodes { nodes: records })?;

		Ok(())
	}

	fn build_record(
		&mut self,
		id: NodeId,
		placement: &Placement,
		client: u32,
	) -> Result<NodeRecord, CollabError> {
		let crdt_id = scene_node_to_crdt(id);
		let node = self
			.crdt
			.tree()
			.get(crdt_id)
			.ok_or(CollabError::SceneNode(id))?;
		let kind = placement.2;
		let behaviour = self.schema.spec(kind).kind();
		let props = read_scene_props(node, behaviour);
		let text = match behaviour {
			NodeKind::Text => Some(self.build_text_record(id, crdt_id, client)?),
			_ => None,
		};

		Ok(NodeRecord {
			id,
			kind,
			parent: placement.0,
			key: placement.1.clone(),
			props,
			text,
		})
	}

	fn build_text_record(
		&mut self,
		id: NodeId,
		crdt_id: CrdtNodeId,
		client: u32,
	) -> Result<Vec<BlockTree>, CollabError> {
		let text_schema = self.schema.text().ok_or(CollabError::SceneNode(id))?;
		let mut mirror = CrdtDocMirror::new(text_schema.clone(), crdt_id);
		let doc = mirror.document(self.crdt, client)?;
		self.texts.insert(id, mirror);

		Ok(doc
			.children(None)
			.iter()
			.filter_map(|&block| doc.tree(block))
			.collect())
	}

	fn reconcile_props(
		&self,
		transaction: &mut Transaction<'_>,
		classified: &ClassifiedChanges,
		inserted: &FxHashSet<NodeId>,
	) -> Result<(), CollabError> {
		let mut targets: Vec<NodeId> = classified
			.scene_nodes
			.iter()
			.chain(classified.scene_props.keys())
			.copied()
			.filter(|id| !inserted.contains(id) && transaction.scene().contains(*id))
			.collect();
		canvist_crdt::sort::sort_unstable(&mut targets);
		targets.dedup();

		for id in targets {
			for prop in self.diff_node_props(transaction.scene(), id, classified) {
				transaction.set(id, prop)?;
			}
		}

		Ok(())
	}

	fn diff_node_props(
		&self,
		scene: &Scene,
		id: NodeId,
		classified: &ClassifiedChanges,
	) -> Vec<Prop> {
		let (Some(node), Some(kind)) = (scene.node(id), scene.kind(id)) else {
			return Vec::new();
		};
		let crdt_id = scene_node_to_crdt(id);
		let Some(crdt_node) = self.crdt.tree().get(crdt_id) else {
			return Vec::new();
		};
		let shared = read_scene_props(crdt_node, kind);

		let keys: Vec<canvist_scene::PropKey> = if classified.scene_nodes.contains(&id) {
			all_prop_keys(node.props(), &shared)
		} else {
			classified
				.scene_props
				.get(&id)
				.into_iter()
				.flatten()
				.filter_map(crdt_key_to_prop)
				.collect()
		};

		keys.into_iter()
			.map(|key| shared.get(&key))
			.filter(|prop| *prop != node.props().get(&prop.key()))
			.collect()
	}

	fn reconcile_text_frames<'l>(
		&mut self,
		transaction: &mut Transaction<'_>,
		text_frames: &FxHashMap<NodeId, ChangeSet>,
		inserted: &FxHashSet<NodeId>,
		lent: &mut Option<&mut (dyn LentText + 'l)>,
	) -> Result<(), CollabError> {
		let mut frame_ids: Vec<NodeId> = text_frames.keys().copied().collect();
		canvist_crdt::sort::sort_unstable(&mut frame_ids);

		for frame_id in frame_ids {
			if inserted.contains(&frame_id) {
				continue;
			}

			let Some(frame_changes) = text_frames.get(&frame_id) else {
				continue;
			};

			if frame_changes.is_empty() {
				continue;
			}

			self.apply_text_frame_changes(transaction, frame_id, frame_changes, lent)?;
		}

		Ok(())
	}

	fn apply_text_frame_changes<'l>(
		&mut self,
		transaction: &mut Transaction<'_>,
		frame_id: NodeId,
		frame_changes: &ChangeSet,
		lent: &mut Option<&mut (dyn LentText + 'l)>,
	) -> Result<(), CollabError> {
		let Some(mirror) = self.texts.get_mut(&frame_id) else {
			return Ok(());
		};
		let crdt = self.crdt;
		let mut apply_to_doc = |doc: &mut Document| -> Result<Commit, CollabError> {
			mirror.reconcile(crdt, doc, frame_changes)
		};

		match lent.as_deref_mut() {
			Some(holder) if holder.node() == frame_id => {
				holder.apply(&mut apply_to_doc)?;
			}
			_ if transaction.scene().contains(frame_id) => {
				transaction.text_external(frame_id, apply_to_doc)?;
			}
			_ => {}
		}

		Ok(())
	}
}

fn is_props_only(changes: &ChangeSet) -> bool {
	!changes.full_sync
		&& changes.nodes.is_empty()
		&& changes.streams.is_empty()
		&& changes.text_inserts.is_empty()
		&& !changes.props.is_empty()
}

fn classify_node_placement(
	plan: &mut StructurePlan,
	id: NodeId,
	desired: Option<Placement>,
	current: Option<Placement>,
) {
	match (desired, current) {
		(Some(target), None) => {
			plan.inserts.push(id);
			plan.placed.insert(id, target);
		}
		(Some(target), Some(cur)) if target.2 != cur.2 => {
			plan.rebuilt.push(id);
			plan.inserts.push(id);
			plan.placed.insert(id, target);
		}
		(Some((parent, key, _, depth)), Some((cur_parent, cur_key, ..)))
			if parent != cur_parent || key != cur_key =>
		{
			plan.moves.push((id, parent, key, depth));
		}
		(None, Some(_)) => plan.vanished.push(id),
		_ => {}
	}
}

fn placement_depth(id: NodeId, placed: &FxHashMap<NodeId, Placement>) -> usize {
	placed.get(&id).map_or(0, |placement| placement.3)
}

fn all_prop_keys(left: &Props, right: &Props) -> Vec<canvist_scene::PropKey> {
	let mut keys: Vec<canvist_scene::PropKey> = canvist_scene::PropKey::CORE.to_vec();
	keys.extend(
		left.custom
			.keys()
			.chain(right.custom.keys())
			.map(|name| canvist_scene::PropKey::Custom(name.clone())),
	);
	keys.extend(
		left.overrides
			.keys()
			.chain(right.overrides.keys())
			.map(|(target, key)| canvist_scene::PropKey::Override(*target, Box::new(key.clone()))),
	);
	canvist_crdt::sort::sort_unstable(&mut keys);
	keys.dedup();

	keys
}

/// Apply moves in an order that never makes a node its own ancestor and
/// executes shallower target placements before deeper ones so valid concurrent
/// reparents do not transiently exceed `MAX_SCENE_DEPTH`.
fn move_all(
	transaction: &mut Transaction<'_>,
	mut moves: Vec<(NodeId, NodeId, FracKey, usize)>,
) -> Result<(), CollabError> {
	canvist_crdt::sort::sort_unstable_by_key(&mut moves, |&(_, _, _, depth)| depth);

	while !moves.is_empty() {
		let scene = transaction.scene();
		let ready = moves
			.iter()
			.position(|&(node, parent, ..)| parent != node && !scene.is_ancestor(node, parent))
			.ok_or(CollabError::Diverged)?;
		let (node, parent, key, _) = moves.remove(ready);
		transaction.step(Step::Move { node, parent, key })?;
	}

	Ok(())
}
