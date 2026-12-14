//! Unified Kleppmann Movable Tree CRDT for both document blocks and canvas scene nodes.
//!
//! Each node stores its current parent, base-256 [`FracKey`], LWW node kind, LWW
//! deletion tombstone, optional text-stream slice binding, fast integer-keyed
//! properties (zero-allocation drag updates), and string-keyed attributes.
//!
//! Concurrent reparenting and cycle creation are resolved strictly commutatively
//! using Kleppmann's undo-do-redo move log ordered by [`LamportStamp`], so any
//! delivery permutation converges to the exact same acyclic tree.

use rustc_hash::FxHashMap;

use crate::collections::ChildSet;
pub use crate::collections::FastProps;
pub use crate::collections::FastPropsIntoIter;
pub use crate::collections::FastPropsIter;
pub use crate::collections::NamedProps;
pub use crate::collections::NamedPropsIntoIter;
pub use crate::collections::NamedPropsIter;
use crate::frac::FracKey;
use crate::peer::LamportStamp;
use crate::peer::NodeId;
use crate::peer::WireOpId;
use crate::value::Value;

/// Maximum retained move-log entries before old causally-applied entries are
/// pruned (when not explicitly pinned for long-horizon out-of-order replay).
const DEFAULT_MOVE_LOG_LIMIT: usize = 65_536;

/// A Last-Write-Wins register ordered by [`LamportStamp`].
#[derive(Clone, Debug, PartialEq)]
pub struct LwwRegister<T> {
	/// Current winning value.
	pub value: T,
	/// Timestamp of the write that set `value`.
	pub stamp: LamportStamp,
}

impl<T> LwwRegister<T> {
	/// Create a register initialized at `stamp`.
	pub const fn new(value: T, stamp: LamportStamp) -> Self {
		Self { value, stamp }
	}

	/// Overwrite if `stamp > self.stamp`. Returns `true` if updated.
	pub fn set(&mut self, value: T, stamp: LamportStamp) -> bool {
		if stamp <= self.stamp {
			return false;
		}

		self.value = value;
		self.stamp = stamp;

		true
	}
}

impl LwwRegister<Value> {
	/// Overwrite from `value` in place when `stamp > self.stamp`, reusing heap
	/// buffers (such as `Value::Transform` boxes) across repeated drag updates.
	pub(crate) fn set_ref(&mut self, value: &Value, stamp: LamportStamp) -> bool {
		if stamp <= self.stamp {
			return false;
		}

		self.value.assign_from(value);
		self.stamp = stamp;

		true
	}
}

/// Property identifier: either a compact integer slot (fast path for hot canvas
/// properties like `Transform`, `Size`, `Color`) or an arbitrary UTF-8 key
/// (document block attributes and custom scene properties).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PropKey {
	/// Compact integer slot.
	Slot(u16),
	/// Arbitrary UTF-8 attribute name.
	Name(String),
}

/// One node in the unified [`MovableTree`].
#[derive(Clone, Debug)]
pub struct TreeNode {
	/// Globally unique node identifier.
	pub id: NodeId,
	/// Application-defined block or scene node type id.
	pub kind: LwwRegister<u16>,
	/// Current active parent (`NodeId::ROOT` for top-level blocks or pages).
	pub parent: NodeId,
	/// Fractional ordering key among `parent`'s children.
	pub key: FracKey,
	/// Timestamp of the winning positioning operation.
	pub pos_stamp: LamportStamp,
	/// Whether this node is tombstoned (supports delete + undo resurrection).
	pub deleted: LwwRegister<bool>,
	/// Owning [`TextStream`](crate::text::TextStream) id if this node carries text.
	pub stream: Option<NodeId>,
	/// Optional `SplitMarker` boundary inside `stream` where this block's text slice starts.
	pub slice_start: Option<WireOpId>,
	/// Canonically ordered fast integer-slot properties.
	pub fast_props: FastProps,
	/// Canonically ordered string-keyed attributes.
	pub named_props: NamedProps,
}

impl TreeNode {
	/// Look up a fast integer-slot property.
	pub fn fast_prop(&self, slot: u16) -> Option<&Value> {
		let value = &self.fast_props.get(slot)?.value;

		if value.is_null() {
			return None;
		}

		Some(value)
	}

	/// Set a fast integer-slot property with LWW timestamp check.
	pub fn set_fast_prop(&mut self, slot: u16, value: Value, stamp: LamportStamp) -> bool {
		self.fast_props.set(slot, value, stamp)
	}

	/// Look up a string-keyed attribute.
	pub fn named_prop(&self, name: &str) -> Option<&Value> {
		let value = &self.named_props.get(name)?.value;

		if value.is_null() {
			return None;
		}

		Some(value)
	}

	/// Set a string-keyed attribute with LWW timestamp check.
	pub fn set_named_prop(&mut self, name: String, value: Value, stamp: LamportStamp) -> bool {
		self.named_props.set(name, value, stamp)
	}

	/// Look up either a fast slot or named property.
	pub fn prop(&self, key: &PropKey) -> Option<&Value> {
		match key {
			PropKey::Slot(slot) => self.fast_prop(*slot),
			PropKey::Name(name) => self.named_prop(name),
		}
	}

	/// Set either a fast slot or named property with LWW resolution.
	pub fn set_prop(&mut self, key: PropKey, value: Value, stamp: LamportStamp) -> bool {
		match key {
			PropKey::Slot(slot) => self.set_fast_prop(slot, value, stamp),
			PropKey::Name(name) => self.set_named_prop(name, value, stamp),
		}
	}

	/// Set either a fast slot or named property from borrowed references, reusing
	/// existing storage on overwrite.
	pub(crate) fn set_prop_ref(
		&mut self,
		key: &PropKey,
		value: &Value,
		stamp: LamportStamp,
	) -> bool {
		match key {
			PropKey::Slot(slot) => self.fast_props.set_ref(*slot, value, stamp),
			PropKey::Name(name) => self.set_named_prop(name.clone(), value.clone(), stamp),
		}
	}
}

/// Recorded move operation in Kleppmann's commutative undo-do-redo log.
#[derive(Clone, Debug)]
struct MoveEntry {
	stamp: LamportStamp,
	node_id: NodeId,
	new_parent: NodeId,
	new_key: FracKey,
	/// Previous state restored if a causally earlier move arrives out of order.
	old_parent: NodeId,
	old_key: FracKey,
	old_stamp: LamportStamp,
	/// Whether this move took effect (false if skipped to prevent a cycle).
	applied: bool,
}

/// Unified movable tree CRDT supporting `O(log siblings)` child ordering,
/// zero-copy subtree reparenting, and commutative cycle breaking.
#[derive(Clone, Debug)]
pub struct MovableTree {
	/// Every known node (live and tombstoned).
	pub nodes: FxHashMap<NodeId, TreeNode>,
	/// Ordered live children per parent (`NodeId::ROOT` holds top-level nodes).
	children: FxHashMap<NodeId, ChildSet>,
	/// Move history ordered strictly ascending by `stamp` for commutative replay.
	move_log: Vec<MoveEntry>,
	/// Maximum move log size retained in memory.
	move_log_limit: usize,
}

impl Default for MovableTree {
	fn default() -> Self {
		Self::new()
	}
}

impl MovableTree {
	/// Create an empty tree with only the implicit [`NodeId::ROOT`].
	pub fn new() -> Self {
		Self {
			nodes: FxHashMap::default(),
			children: FxHashMap::default(),
			move_log: Vec::new(),
			move_log_limit: DEFAULT_MOVE_LOG_LIMIT,
		}
	}

	/// Pre-allocate storage for `capacity` nodes.
	pub fn with_capacity(capacity: usize) -> Self {
		let mut nodes = FxHashMap::default();
		nodes.reserve(capacity);

		Self {
			nodes,
			children: FxHashMap::default(),
			move_log: Vec::new(),
			move_log_limit: DEFAULT_MOVE_LOG_LIMIT,
		}
	}

	/// Number of total nodes (live + tombstoned).
	pub fn node_count(&self) -> usize {
		self.nodes.len()
	}

	/// Look up a node by id.
	pub fn get(&self, node_id: NodeId) -> Option<&TreeNode> {
		self.nodes.get(&node_id)
	}

	/// Iterate over live child ids of `parent` in document/layer order.
	pub fn children(&self, parent: NodeId) -> impl Iterator<Item = NodeId> + '_ {
		self.children
			.get(&parent)
			.into_iter()
			.flat_map(|set| set.iter().map(|(_, child_id)| *child_id))
	}

	/// Number of live children directly under `parent`.
	pub fn child_count(&self, parent: NodeId) -> usize {
		self.children.get(&parent).map_or(0, ChildSet::len)
	}

	/// Return the `index`-th live child of `parent`, if in bounds.
	pub fn child_at(&self, parent: NodeId, index: usize) -> Option<NodeId> {
		self.children
			.get(&parent)?
			.nth(index)
			.map(|(_, child_id)| *child_id)
	}

	/// Return the live sibling immediately preceding `node_id` under its parent
	/// in `O(log siblings)` time, if any.
	pub fn prev_sibling(&self, node_id: NodeId) -> Option<NodeId> {
		let node = self.nodes.get(&node_id)?;

		if node.deleted.value {
			return None;
		}

		let siblings = self.children.get(&node.parent)?;
		let anchor = (node.key.clone(), node_id);

		siblings.prev_before(&anchor).map(|(_, prev_id)| *prev_id)
	}

	/// Return the live sibling immediately following `node_id` under its parent
	/// in `O(log siblings)` time, if any.
	pub fn next_sibling(&self, node_id: NodeId) -> Option<NodeId> {
		let node = self.nodes.get(&node_id)?;

		if node.deleted.value {
			return None;
		}

		let siblings = self.children.get(&node.parent)?;
		let anchor = (node.key.clone(), node_id);

		siblings.next_after(&anchor).map(|(_, next_id)| *next_id)
	}

	/// Generate a [`FracKey`] that places a new child at `index` under `parent`.
	pub fn key_at_index(&self, parent: NodeId, index: usize, jitter: u64) -> FracKey {
		let Some(siblings) = self.children.get(&parent) else {
			return FracKey::from_index(0);
		};

		if siblings.is_empty() {
			return FracKey::from_index(0);
		}

		if index == 0 {
			let first = siblings.first().map(|(key, _)| key);
			return FracKey::between_with_jitter(None, first, jitter);
		}

		if index >= siblings.len() {
			let last = siblings.last().map(|(key, _)| key);
			return FracKey::between_with_jitter(last, None, jitter);
		}

		let left = siblings.nth(index - 1).map(|(key, _)| key);
		let right = siblings.nth(index).map(|(key, _)| key);

		FracKey::between_with_jitter(left, right, jitter)
	}

	/// Generate a [`FracKey`] immediately after `sibling_id` under `parent` in
	/// `O(log siblings)` time.
	pub fn key_after(&self, parent: NodeId, sibling_id: NodeId, jitter: u64) -> FracKey {
		let Some(sibling_key) = self.nodes.get(&sibling_id).map(|node| &node.key) else {
			return self.key_at_index(parent, usize::MAX, jitter);
		};

		let Some(siblings) = self.children.get(&parent) else {
			return FracKey::after(sibling_key);
		};

		let anchor = (sibling_key.clone(), sibling_id);
		let next_key = siblings.next_after(&anchor).map(|(key, _)| key);

		FracKey::between_with_jitter(Some(sibling_key), next_key, jitter)
	}

	/// Generate a [`FracKey`] immediately before `sibling_id` under `parent` in
	/// `O(log siblings)` time.
	pub fn key_before(&self, parent: NodeId, sibling_id: NodeId, jitter: u64) -> FracKey {
		let Some(sibling_key) = self.nodes.get(&sibling_id).map(|node| &node.key) else {
			return self.key_at_index(parent, 0, jitter);
		};

		let Some(siblings) = self.children.get(&parent) else {
			return FracKey::before(sibling_key);
		};

		let anchor = (sibling_key.clone(), sibling_id);
		let prev_key = siblings.prev_before(&anchor).map(|(key, _)| key);

		FracKey::between_with_jitter(prev_key, Some(sibling_key), jitter)
	}

	/// Whether `node_id` is live and reachable from [`NodeId::ROOT`].
	pub fn is_live(&self, mut node_id: NodeId) -> bool {
		let mut hops = 0usize;
		let max_hops = self.nodes.len() + 1;

		while !node_id.is_root() {
			if hops >= max_hops {
				return false;
			}

			let Some(node) = self.nodes.get(&node_id) else {
				return false;
			};

			if node.deleted.value {
				return false;
			}

			node_id = node.parent;
			hops += 1;
		}

		true
	}

	/// Insert or merge a node creation operation.
	///
	/// Idempotent: if `node_id` already exists (for instance via duplicate
	/// delivery or an earlier out-of-order move), metadata merges via LWW.
	#[allow(clippy::too_many_arguments)]
	pub fn insert_node(
		&mut self,
		node_id: NodeId,
		kind: u16,
		parent: NodeId,
		key: FracKey,
		stamp: LamportStamp,
		stream: Option<NodeId>,
		slice_start: Option<WireOpId>,
	) -> bool {
		self.insert_node_recording(node_id, kind, parent, key, stamp, stream, slice_start, None)
	}

	/// Like [`Self::insert_node`], appending any node ids affected by a
	/// replayed move-log entry into `affected`.
	#[allow(clippy::too_many_arguments)]
	pub(crate) fn insert_node_recording(
		&mut self,
		node_id: NodeId,
		kind: u16,
		parent: NodeId,
		key: FracKey,
		stamp: LamportStamp,
		stream: Option<NodeId>,
		slice_start: Option<WireOpId>,
		affected: Option<&mut Vec<NodeId>>,
	) -> bool {
		if node_id.is_root() {
			return false;
		}

		if self.nodes.contains_key(&node_id) {
			let updated = self.merge_existing_insert(node_id, kind, stamp, stream, slice_start);
			let moved = self.apply_move_recording(node_id, parent, key, stamp, affected);
			return updated || moved;
		}

		let target_parent = if self.would_cycle(node_id, parent) {
			NodeId::ROOT
		} else {
			parent
		};

		let node = TreeNode {
			id: node_id,
			kind: LwwRegister::new(kind, stamp),
			parent: target_parent,
			key: key.clone(),
			pos_stamp: stamp,
			deleted: LwwRegister::new(false, LamportStamp::ZERO),
			stream,
			slice_start,
			fast_props: FastProps::new(),
			named_props: NamedProps::new(),
		};

		self.link(target_parent, key, node_id);
		self.nodes.insert(node_id, node);

		true
	}

	fn merge_existing_insert(
		&mut self,
		node_id: NodeId,
		kind: u16,
		stamp: LamportStamp,
		stream: Option<NodeId>,
		slice_start: Option<WireOpId>,
	) -> bool {
		let Some(node) = self.nodes.get_mut(&node_id) else {
			return false;
		};

		let mut changed = node.kind.set(kind, stamp);

		if node.stream.is_none() && stream.is_some() {
			node.stream = stream;
			changed = true;
		}

		if node.slice_start.is_none() && slice_start.is_some() {
			node.slice_start = slice_start;
			changed = true;
		}

		changed
	}

	/// Insert a split block node, or resurrect an existing tombstoned split block
	/// with a fresh `slice_start` marker when re-splitting after a join or undo.
	#[allow(clippy::too_many_arguments)]
	pub fn rebind_split_node(
		&mut self,
		node_id: NodeId,
		kind: u16,
		parent: NodeId,
		key: FracKey,
		stamp: LamportStamp,
		stream: NodeId,
		slice_start: WireOpId,
	) -> bool {
		if !self.nodes.contains_key(&node_id) {
			return self.insert_node(
				node_id,
				kind,
				parent,
				key,
				stamp,
				Some(stream),
				Some(slice_start),
			);
		}

		let is_deleted = self
			.nodes
			.get(&node_id)
			.is_some_and(|node| node.deleted.value);
		let mut changed = if is_deleted {
			self.set_deleted(node_id, false, stamp)
		} else {
			false
		};

		if let Some(node) = self.nodes.get_mut(&node_id) {
			changed |= node.kind.set(kind, stamp);

			if node.pos_stamp < stamp
				|| (node.pos_stamp == stamp && node.slice_start != Some(slice_start))
			{
				node.stream = Some(stream);
				node.slice_start = Some(slice_start);
				changed = true;
			}
		}

		changed |= self.apply_move(node_id, parent, key, stamp);

		changed
	}

	/// Apply a Kleppmann movable-tree reparent/reorder operation.
	///
	/// Strictly commutative across peers: if an earlier-timestamped move arrives
	/// after later moves, the conflicting suffix is undone, the move is inserted
	/// at its exact total-order position, and the suffix is replayed.
	pub fn apply_move(
		&mut self,
		node_id: NodeId,
		new_parent: NodeId,
		new_key: FracKey,
		stamp: LamportStamp,
	) -> bool {
		self.apply_move_recording(node_id, new_parent, new_key, stamp, None)
	}

	/// Like [`MovableTree::apply_move`], optionally appending every node id
	/// whose effective placement changed (including cycle-replay casualties) to
	/// `affected`.
	pub fn apply_move_recording(
		&mut self,
		node_id: NodeId,
		new_parent: NodeId,
		new_key: FracKey,
		stamp: LamportStamp,
		mut affected: Option<&mut Vec<NodeId>>,
	) -> bool {
		if node_id.is_root() || !self.nodes.contains_key(&node_id) {
			return false;
		}

		// Fast path: incoming move is newer than everything in the move log.
		let is_latest = self.move_log.last().is_none_or(|last| stamp > last.stamp);

		if is_latest {
			let entry = self.do_move_entry(node_id, new_parent, new_key, stamp);
			let applied = entry.applied;
			self.push_move_entry(entry);

			if applied && let Some(out) = affected {
				out.push(node_id);
			}

			return applied;
		}

		// Duplicate move check.
		let Err(insert_pos) = self
			.move_log
			.binary_search_by_key(&stamp, |entry| entry.stamp)
		else {
			return false;
		};

		// Kleppmann undo-do-redo replay for strictly commutative convergence.
		let suffix = self.move_log.split_off(insert_pos);

		for entry in suffix.iter().rev() {
			self.undo_move_entry(entry);
		}

		let inserted = self.do_move_entry(node_id, new_parent, new_key, stamp);
		let applied = inserted.applied;
		self.move_log.push(inserted);

		if let Some(out) = affected.as_deref_mut() {
			out.push(node_id);
		}

		for old in suffix {
			if let Some(out) = affected.as_deref_mut() {
				out.push(old.node_id);
			}

			let replayed = self.do_move_entry(old.node_id, old.new_parent, old.new_key, old.stamp);
			self.move_log.push(replayed);
		}

		self.trim_move_log();

		applied
	}

	fn do_move_entry(
		&mut self,
		node_id: NodeId,
		new_parent: NodeId,
		new_key: FracKey,
		stamp: LamportStamp,
	) -> MoveEntry {
		let (old_parent, old_key, old_stamp, is_deleted) = {
			let node = &self.nodes[&node_id];
			(
				node.parent,
				node.key.clone(),
				node.pos_stamp,
				node.deleted.value,
			)
		};

		if stamp <= old_stamp || self.would_cycle(node_id, new_parent) {
			return MoveEntry {
				stamp,
				node_id,
				new_parent,
				new_key,
				old_parent,
				old_key,
				old_stamp,
				applied: false,
			};
		}

		if !is_deleted {
			self.unlink(old_parent, &old_key, node_id);
			self.link(new_parent, new_key.clone(), node_id);
		}

		if let Some(node) = self.nodes.get_mut(&node_id) {
			node.parent = new_parent;
			node.key = new_key.clone();
			node.pos_stamp = stamp;
		}

		MoveEntry {
			stamp,
			node_id,
			new_parent,
			new_key,
			old_parent,
			old_key,
			old_stamp,
			applied: true,
		}
	}

	fn undo_move_entry(&mut self, entry: &MoveEntry) {
		if !entry.applied {
			return;
		}

		let Some(node) = self.nodes.get(&entry.node_id) else {
			return;
		};

		let is_deleted = node.deleted.value;
		let cur_parent = node.parent;
		let cur_key = node.key.clone();

		if !is_deleted {
			self.unlink(cur_parent, &cur_key, entry.node_id);
			self.link(entry.old_parent, entry.old_key.clone(), entry.node_id);
		}

		if let Some(node_mut) = self.nodes.get_mut(&entry.node_id) {
			node_mut.parent = entry.old_parent;
			node_mut.key = entry.old_key.clone();
			node_mut.pos_stamp = entry.old_stamp;
		}
	}

	fn push_move_entry(&mut self, entry: MoveEntry) {
		self.move_log.push(entry);
		self.trim_move_log();
	}

	fn trim_move_log(&mut self) {
		if self.move_log.len() <= self.move_log_limit {
			return;
		}

		let drop_count = self.move_log.len() - (self.move_log_limit / 2);
		self.move_log.drain(..drop_count);
	}

	/// Delete or restore (for undo) `node_id` with LWW timestamp precedence.
	pub fn set_deleted(&mut self, node_id: NodeId, deleted: bool, stamp: LamportStamp) -> bool {
		let Some(node) = self.nodes.get_mut(&node_id) else {
			return false;
		};

		let was_deleted = node.deleted.value;

		if !node.deleted.set(deleted, stamp) {
			return false;
		}

		if was_deleted == deleted {
			return true;
		}

		let parent = node.parent;
		let key = node.key.clone();

		if deleted {
			self.unlink(parent, &key, node_id);
		} else {
			self.link(parent, key, node_id);
		}

		true
	}

	/// Update `node_id`'s block or scene node type with LWW resolution.
	pub fn set_kind(&mut self, node_id: NodeId, kind: u16, stamp: LamportStamp) -> bool {
		let Some(node) = self.nodes.get_mut(&node_id) else {
			return false;
		};

		node.kind.set(kind, stamp)
	}

	/// Set a property or attribute on `node_id` with LWW resolution.
	pub fn set_prop(
		&mut self,
		node_id: NodeId,
		key: PropKey,
		value: Value,
		stamp: LamportStamp,
	) -> bool {
		let Some(node) = self.nodes.get_mut(&node_id) else {
			return false;
		};

		node.set_prop(key, value, stamp)
	}

	/// Set a property or attribute on `node_id` from borrowed references,
	/// reusing existing storage on overwrite.
	pub(crate) fn set_prop_ref(
		&mut self,
		node_id: NodeId,
		key: &PropKey,
		value: &Value,
		stamp: LamportStamp,
	) -> bool {
		let Some(node) = self.nodes.get_mut(&node_id) else {
			return false;
		};

		node.set_prop_ref(key, value, stamp)
	}

	/// Whether placing `node_id` under `candidate_parent` would create a cycle.
	pub fn would_cycle(&self, node_id: NodeId, mut candidate_parent: NodeId) -> bool {
		let mut steps = 0usize;
		let limit = self.nodes.len() + 1;

		while !candidate_parent.is_root() {
			if candidate_parent == node_id {
				return true;
			}

			if steps >= limit {
				return true;
			}

			let Some(parent_node) = self.nodes.get(&candidate_parent) else {
				return false;
			};

			candidate_parent = parent_node.parent;
			steps += 1;
		}

		false
	}

	/// Insert a fully hydrated node directly (used by deterministic snapshot decoding).
	pub(crate) fn restore_node(&mut self, node: TreeNode) {
		let node_id = node.id;

		if !node.deleted.value {
			self.link(node.parent, node.key.clone(), node_id);
		}

		self.nodes.insert(node_id, node);
	}

	/// Drop permanently deleted nodes whose subtrees are no longer referenced
	/// (used during shallow epoch compaction).
	pub fn purge_deleted(&mut self) -> usize {
		let before = self.nodes.len();
		self.nodes.retain(|_, node| !node.deleted.value);
		self.move_log.clear();

		before - self.nodes.len()
	}

	/// Return all node ids sorted canonically by `NodeId` for deterministic encoding.
	pub fn sorted_node_ids(&self) -> Vec<NodeId> {
		let mut ids: Vec<NodeId> = self.nodes.keys().copied().collect();
		crate::sort::sort_unstable(&mut ids);

		ids
	}

	fn link(&mut self, parent: NodeId, key: FracKey, child: NodeId) {
		self.children
			.entry(parent)
			.or_default()
			.insert((key, child));
	}

	fn unlink(&mut self, parent: NodeId, key: &FracKey, child: NodeId) {
		let Some(siblings) = self.children.get_mut(&parent) else {
			return;
		};

		siblings.remove(&(key.clone(), child));

		if siblings.is_empty() {
			self.children.remove(&parent);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::peer::PeerId;

	const FRESH_PROP_COUNT: usize = 2_048;
	const TEST_NODE_KIND: u16 = 100;

	fn make_test_tree(node_id: NodeId, stamp: LamportStamp) -> MovableTree {
		let mut tree = MovableTree::new();
		tree.insert_node(
			node_id,
			TEST_NODE_KIND,
			NodeId::ROOT,
			FracKey::from_index(0),
			stamp,
			None,
			None,
		);

		tree
	}

	fn sample_named_props(peer: PeerId) -> Vec<(String, Value, LamportStamp)> {
		(0..FRESH_PROP_COUNT)
			.map(|idx| {
				(
					format!("attr_{idx:05}"),
					Value::Int(idx as i64),
					LamportStamp::new((idx + 2) as u64, peer),
				)
			})
			.collect()
	}

	fn assert_named_props_lookup_and_order(
		node: &TreeNode,
		entries: &[(String, Value, LamportStamp)],
	) {
		for (name, expected_value, expected_stamp) in entries {
			assert_eq!(node.named_prop(name), Some(expected_value));
			let reg = node.named_props.get(name).expect("register");
			assert_eq!(&reg.value, expected_value);
			assert_eq!(reg.stamp, *expected_stamp);
		}

		assert_eq!(node.named_prop("absent"), None);

		let iterated_keys: Vec<&str> = node
			.named_props
			.iter()
			.map(|(name, _)| name.as_str())
			.collect();
		let expected_keys: Vec<&str> = entries.iter().map(|(name, ..)| name.as_str()).collect();
		assert_eq!(iterated_keys, expected_keys);

		let borrowed_keys: Vec<&str> = (&node.named_props)
			.into_iter()
			.map(|(name, _)| name.as_str())
			.collect();
		assert_eq!(borrowed_keys, expected_keys);
	}

	#[test]
	fn node_named_props_match_across_ascending_and_descending_inserts() {
		let peer = PeerId::new(1).expect("peer");
		let node_id = NodeId::new(peer, 1);
		let init_stamp = LamportStamp::new(1, peer);
		let entries = sample_named_props(peer);

		let mut asc_tree = make_test_tree(node_id, init_stamp);
		let mut desc_tree = make_test_tree(node_id, init_stamp);

		for (name, value, stamp) in &entries {
			assert!(asc_tree.set_prop(node_id, PropKey::Name(name.clone()), value.clone(), *stamp));
		}

		for (name, value, stamp) in entries.iter().rev() {
			assert!(desc_tree.set_prop(
				node_id,
				PropKey::Name(name.clone()),
				value.clone(),
				*stamp,
			));
		}

		let asc_node = asc_tree.get(node_id).expect("asc node");
		let desc_node = desc_tree.get(node_id).expect("desc node");

		assert_eq!(asc_node.named_props.len(), FRESH_PROP_COUNT);
		assert_eq!(asc_node.named_props, desc_node.named_props);
		assert_named_props_lookup_and_order(desc_node, &entries);
	}

	const ABSENT_SLOT: u16 = u16::MAX;

	fn sample_fast_props(peer: PeerId) -> Vec<(u16, Value, LamportStamp)> {
		(0..FRESH_PROP_COUNT as u16)
			.map(|slot| {
				(
					slot,
					Value::Int(i64::from(slot)),
					LamportStamp::new(u64::from(slot) + 2, peer),
				)
			})
			.collect()
	}

	fn assert_fast_props_lookup_and_order(node: &TreeNode, entries: &[(u16, Value, LamportStamp)]) {
		for (slot, expected_value, expected_stamp) in entries {
			assert_eq!(node.fast_prop(*slot), Some(expected_value));
			let reg = node.fast_props.get(*slot).expect("register");
			assert_eq!(&reg.value, expected_value);
			assert_eq!(reg.stamp, *expected_stamp);
		}

		assert_eq!(node.fast_prop(ABSENT_SLOT), None);

		let iterated_slots: Vec<u16> = node.fast_props.iter().map(|(&slot, _)| slot).collect();
		let expected_slots: Vec<u16> = entries.iter().map(|&(slot, ..)| slot).collect();
		assert_eq!(iterated_slots, expected_slots);

		let borrowed_slots: Vec<u16> = (&node.fast_props)
			.into_iter()
			.map(|(&slot, _)| slot)
			.collect();
		assert_eq!(borrowed_slots, expected_slots);
	}

	#[test]
	fn node_fast_props_match_across_ascending_and_descending_inserts() {
		let peer = PeerId::new(1).expect("peer");
		let node_id = NodeId::new(peer, 1);
		let init_stamp = LamportStamp::new(1, peer);
		let entries = sample_fast_props(peer);

		let mut asc_tree = make_test_tree(node_id, init_stamp);
		let mut desc_tree = make_test_tree(node_id, init_stamp);

		for (slot, value, stamp) in &entries {
			assert!(asc_tree.set_prop(node_id, PropKey::Slot(*slot), value.clone(), *stamp));
		}

		for (slot, value, stamp) in entries.iter().rev() {
			assert!(desc_tree.set_prop(node_id, PropKey::Slot(*slot), value.clone(), *stamp));
		}

		let asc_node = asc_tree.get(node_id).expect("asc node");
		let desc_node = desc_tree.get(node_id).expect("desc node");

		assert_eq!(asc_node.fast_props.len(), FRESH_PROP_COUNT);
		assert_eq!(asc_node.fast_props, desc_node.fast_props);
		assert_fast_props_lookup_and_order(desc_node, &entries);
	}
}
