//! Intrusive parent-pointer B+ tree backing [`TextStream`].
//!
//! Each node tracks `live_bytes` (for `O(log runs)` UTF-8 byte-offset seeks),
//! `total_units` (for `O(log runs)` global document-order comparisons during
//! `FugueMax` conflict resolution), and `split_markers` (for `O(1)` unsplit
//! slice checks and fast leaf-skipping across split streams). Every run's start
//! `OpId` is indexed in a flat `BTreeMap<OpId, u32>`, giving `O(log runs)`
//! lookup across 1,000,000+ peers with zero per-peer `Vec` allocations and zero
//! `O(N)` memmoves on split.

use crate::peer::NONE_INDEX;
use crate::peer::OpId;
use crate::text::Run;
use crate::text::RunKind;
use crate::text::RunPos;
use crate::text::TextStream;

/// Maximum runs stored in one B+ tree leaf before splitting.
pub(crate) const LEAF_MAX: usize = 64;
/// Maximum child pointers stored in one B+ tree internal node before splitting.
pub(crate) const INTERNAL_MAX: usize = 32;

/// Summary metrics propagated up B+ tree internal nodes.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Metrics {
	pub(crate) live_bytes: u32,
	pub(crate) total_units: u32,
	pub(crate) split_markers: u32,
}

impl Metrics {
	pub(crate) const fn from_run(run: &Run) -> Self {
		let split_markers = if !run.deleted && matches!(run.kind, RunKind::SplitMarker { .. }) {
			1
		} else {
			0
		};

		Self {
			live_bytes: run.live_bytes(),
			total_units: run.clock_len(),
			split_markers,
		}
	}

	pub(crate) const fn add(self, other: Self) -> Self {
		Self {
			live_bytes: self.live_bytes + other.live_bytes,
			total_units: self.total_units + other.total_units,
			split_markers: self.split_markers + other.split_markers,
		}
	}
}

/// Leaf node storing contiguous runs in document order.
#[derive(Clone, Debug)]
pub(crate) struct LeafNode {
	pub(crate) runs: Vec<Run>,
	pub(crate) metrics: Metrics,
	pub(crate) prev: u32,
	pub(crate) next: u32,
	pub(crate) parent: u32,
}

/// Internal B+ tree routing node storing per-child live-byte, total-unit, and
/// split-marker weights.
#[derive(Clone, Debug)]
pub(crate) struct InternalNode {
	pub(crate) children: Vec<u32>,
	pub(crate) weights: Vec<Metrics>,
	pub(crate) metrics: Metrics,
	pub(crate) parent: u32,
}

/// Arena-allocated B+ tree node.
#[derive(Clone, Debug)]
pub(crate) enum BTreeNode {
	Leaf(LeafNode),
	Internal(InternalNode),
}

impl BTreeNode {
	pub(crate) fn new_leaf() -> Self {
		Self::Leaf(LeafNode {
			runs: Vec::new(),
			metrics: Metrics::default(),
			prev: NONE_INDEX,
			next: NONE_INDEX,
			parent: NONE_INDEX,
		})
	}

	pub(crate) const fn metrics(&self) -> Metrics {
		match self {
			Self::Leaf(leaf) => leaf.metrics,
			Self::Internal(internal) => internal.metrics,
		}
	}

	pub(crate) const fn live_bytes(&self) -> u32 {
		self.metrics().live_bytes
	}

	pub(crate) const fn total_units(&self) -> u32 {
		self.metrics().total_units
	}

	pub(crate) const fn split_markers(&self) -> u32 {
		self.metrics().split_markers
	}

	pub(crate) const fn parent(&self) -> u32 {
		match self {
			Self::Leaf(leaf) => leaf.parent,
			Self::Internal(internal) => internal.parent,
		}
	}

	pub(crate) fn set_parent(&mut self, parent: u32) {
		match self {
			Self::Leaf(leaf) => leaf.parent = parent,
			Self::Internal(internal) => internal.parent = parent,
		}
	}

	pub(crate) fn as_leaf(&self) -> &LeafNode {
		match self {
			Self::Leaf(leaf) => leaf,
			Self::Internal(_) => unreachable!("expected B+ tree leaf node"),
		}
	}

	pub(crate) fn as_leaf_mut(&mut self) -> &mut LeafNode {
		match self {
			Self::Leaf(leaf) => leaf,
			Self::Internal(_) => unreachable!("expected B+ tree leaf node"),
		}
	}

	pub(crate) fn as_internal(&self) -> &InternalNode {
		match self {
			Self::Internal(internal) => internal,
			Self::Leaf(_) => unreachable!("expected B+ tree internal node"),
		}
	}

	pub(crate) fn as_internal_mut(&mut self) -> &mut InternalNode {
		match self {
			Self::Internal(internal) => internal,
			Self::Leaf(_) => unreachable!("expected B+ tree internal node"),
		}
	}
}

impl TextStream {
	/// Fast bulk append used during snapshot decoding and GC compaction.
	pub(crate) fn append_run_bulk(&mut self, run: Run) {
		let leaf = self.last_leaf;
		let index = self.nodes[leaf as usize].as_leaf().runs.len();
		self.insert_run_at(RunPos { leaf, index }, run);
	}

	/// Locate the run containing `target` in `O(log runs)` time via `op_index`.
	///
	/// Returns `(RunPos, offset_within_run)`.
	pub(crate) fn find_op(&self, target: OpId) -> Option<(RunPos, u32)> {
		if target.is_root() {
			return None;
		}

		let (&start_id, &leaf_idx) = self.op_index.range(..=target).next_back()?;

		if start_id.peer != target.peer {
			return None;
		}

		let leaf = self.nodes[leaf_idx as usize].as_leaf();

		for (index, run) in leaf.runs.iter().enumerate() {
			if run.op_id == start_id && run.contains_op(target) {
				let offset = target.clock - run.op_id.clock;
				return Some((
					RunPos {
						leaf: leaf_idx,
						index,
					},
					offset,
				));
			}
		}

		None
	}

	/// Seek to live UTF-8 byte offset `target_byte` in `O(log runs)` time.
	///
	/// Returns `(leaf, run_index, offset_inside_run)` where `run_index == runs.len()`
	/// indicates the very end of the stream.
	pub(crate) fn seek_live_byte(&self, target_byte: usize) -> (u32, usize, u32) {
		let mut remaining = target_byte as u32;
		let total = self.nodes[self.root as usize].live_bytes();

		if remaining >= total {
			let leaf = self.last_leaf;
			let count = self.nodes[leaf as usize].as_leaf().runs.len();

			return (leaf, count, 0);
		}

		let mut current = self.root;

		loop {
			match &self.nodes[current as usize] {
				BTreeNode::Internal(internal) => {
					current = choose_child_for_byte(internal, &mut remaining);
				}
				BTreeNode::Leaf(leaf) => {
					let (index, inner) = find_run_for_byte(leaf, remaining);

					return (current, index, inner);
				}
			}
		}
	}

	/// Compute the exact live UTF-8 byte offset of `(pos, inner_offset)` in `O(log runs)`.
	pub(crate) fn live_byte_of_pos(&self, pos: RunPos, inner_offset: u32) -> usize {
		let leaf = self.nodes[pos.leaf as usize].as_leaf();
		let mut bytes: u32 = inner_offset;

		for run in leaf.runs.iter().take(pos.index) {
			bytes += run.live_bytes();
		}

		let mut child = pos.leaf;
		let mut parent = leaf.parent;

		while parent != NONE_INDEX {
			let internal = self.nodes[parent as usize].as_internal();

			for (idx, &slot) in internal.children.iter().enumerate() {
				if slot == child {
					break;
				}

				bytes += internal.weights[idx].live_bytes;
			}

			child = parent;
			parent = internal.parent;
		}

		bytes as usize
	}

	/// Compute the exact global document-order index (`total_units` before `(pos, inner_offset)`)
	/// in `O(log runs)` time for `FugueMax` origin ordering.
	pub(crate) fn total_order_of_pos(&self, pos: RunPos, inner_offset: u32) -> u32 {
		let leaf = self.nodes[pos.leaf as usize].as_leaf();
		let mut units: u32 = inner_offset;

		for run in leaf.runs.iter().take(pos.index) {
			units += run.clock_len();
		}

		let mut child = pos.leaf;
		let mut parent = leaf.parent;

		while parent != NONE_INDEX {
			let internal = self.nodes[parent as usize].as_internal();

			for (idx, &slot) in internal.children.iter().enumerate() {
				if slot == child {
					break;
				}

				units += internal.weights[idx].total_units;
			}

			child = parent;
			parent = internal.parent;
		}

		units
	}

	/// Advance a [`RunPos`] to the next run in document order, or `None` at end of stream.
	pub(crate) fn next_pos(&self, pos: RunPos) -> Option<RunPos> {
		let leaf = self.nodes[pos.leaf as usize].as_leaf();

		if pos.index + 1 < leaf.runs.len() {
			return Some(RunPos {
				leaf: pos.leaf,
				index: pos.index + 1,
			});
		}

		let mut next_leaf = leaf.next;

		while next_leaf != NONE_INDEX {
			let candidate = self.nodes[next_leaf as usize].as_leaf();

			if !candidate.runs.is_empty() {
				return Some(RunPos {
					leaf: next_leaf,
					index: 0,
				});
			}

			next_leaf = candidate.next;
		}

		None
	}

	/// Move backward one run from `(leaf, index)` in document order, if any.
	pub(crate) fn prev_run_before(&self, leaf_idx: u32, index: usize) -> Option<RunPos> {
		if index > 0 {
			return Some(RunPos {
				leaf: leaf_idx,
				index: index - 1,
			});
		}

		let mut prev_leaf = self.nodes[leaf_idx as usize].as_leaf().prev;

		while prev_leaf != NONE_INDEX {
			let candidate = self.nodes[prev_leaf as usize].as_leaf();

			if !candidate.runs.is_empty() {
				return Some(RunPos {
					leaf: prev_leaf,
					index: candidate.runs.len() - 1,
				});
			}

			prev_leaf = candidate.prev;
		}

		None
	}

	/// Return the first valid run position at or after `(leaf, index)`.
	pub(crate) fn normalize_pos(&self, mut leaf_idx: u32, mut index: usize) -> Option<RunPos> {
		while leaf_idx != NONE_INDEX {
			let leaf = self.nodes[leaf_idx as usize].as_leaf();

			if index < leaf.runs.len() {
				return Some(RunPos {
					leaf: leaf_idx,
					index,
				});
			}

			leaf_idx = leaf.next;
			index = 0;
		}

		None
	}

	/// Split a text run at `split_offset` (`0 < split_offset < byte_len`) into
	/// two adjacent runs in the same leaf. Returns the position of the right half.
	pub(crate) fn split_run_at(&mut self, pos: RunPos, split_offset: u32) -> RunPos {
		let right_run = {
			let leaf = self.nodes[pos.leaf as usize].as_leaf_mut();
			let run = &mut leaf.runs[pos.index];

			let RunKind::Text {
				buf_offset,
				byte_len,
			} = run.kind
			else {
				unreachable!("only text runs can be split");
			};

			let right_len = byte_len - split_offset;
			let right_id = run.op_id.advance(split_offset);
			let left_end_id = run.op_id.advance(split_offset - 1);
			let right_origin_right = run.origin_right;
			let deleted = run.deleted;

			run.kind = RunKind::Text {
				buf_offset,
				byte_len: split_offset,
			};

			Run {
				op_id: right_id,
				origin_left: left_end_id,
				origin_right: right_origin_right,
				deleted,
				kind: RunKind::Text {
					buf_offset: buf_offset + split_offset,
					byte_len: right_len,
				},
			}
		};

		let right_id = right_run.op_id;
		let leaf_idx = pos.leaf;
		let right_index = pos.index + 1;

		{
			let leaf = self.nodes[leaf_idx as usize].as_leaf_mut();
			leaf.runs.insert(right_index, right_run);
		}

		self.op_index.insert(right_id, leaf_idx);
		self.cursor_leaf = leaf_idx;

		if self.nodes[leaf_idx as usize].as_leaf().runs.len() > LEAF_MAX {
			let split_point = self.split_leaf(leaf_idx);

			if right_index >= split_point.left_len {
				return RunPos {
					leaf: split_point.right_leaf,
					index: right_index - split_point.left_len,
				};
			}
		}

		RunPos {
			leaf: leaf_idx,
			index: right_index,
		}
	}

	/// Insert `run` into `pos.leaf` at `pos.index`, updating B+ tree weights and
	/// splitting leaves as needed.
	pub(crate) fn insert_run_at(&mut self, pos: RunPos, run: Run) -> RunPos {
		let delta = Metrics::from_run(&run);
		let run_id = run.op_id;
		let leaf_idx = pos.leaf;

		{
			let leaf = self.nodes[leaf_idx as usize].as_leaf_mut();
			leaf.runs.insert(pos.index, run);
			leaf.metrics = leaf.metrics.add(delta);
		}

		self.op_index.insert(run_id, leaf_idx);
		self.bubble_metrics(leaf_idx);
		self.cursor_leaf = leaf_idx;

		if self.nodes[leaf_idx as usize].as_leaf().runs.len() > LEAF_MAX {
			let split = self.split_leaf(leaf_idx);

			if pos.index >= split.left_len {
				return RunPos {
					leaf: split.right_leaf,
					index: pos.index - split.left_len,
				};
			}
		}

		pos
	}

	/// Extend an existing live text run in place (zero-cost sequential typing coalescing).
	pub(crate) fn extend_text_run_in_place(&mut self, pos: RunPos, extra_bytes: u32) {
		let leaf = self.nodes[pos.leaf as usize].as_leaf_mut();
		let run = &mut leaf.runs[pos.index];

		if let RunKind::Text { byte_len, .. } = &mut run.kind {
			*byte_len += extra_bytes;
		}

		leaf.metrics.live_bytes += extra_bytes;
		leaf.metrics.total_units += extra_bytes;
		self.cursor_leaf = pos.leaf;
		self.bubble_metrics(pos.leaf);
	}

	/// Mark an entire run as deleted (tombstone) and propagate live-byte and
	/// split-marker decreases.
	pub(crate) fn mark_run_deleted(&mut self, pos: RunPos) -> bool {
		let leaf = self.nodes[pos.leaf as usize].as_leaf_mut();
		let run = &mut leaf.runs[pos.index];

		if run.deleted {
			return false;
		}

		let removed_live = run.live_bytes();
		let was_split = matches!(run.kind, RunKind::SplitMarker { .. });
		run.deleted = true;
		leaf.metrics.live_bytes -= removed_live;

		if was_split {
			leaf.metrics.split_markers -= 1;
		}

		self.cursor_leaf = pos.leaf;

		if removed_live > 0 || was_split {
			self.bubble_metrics(pos.leaf);
		}

		true
	}

	/// Coalesce a newly-tombstoned run at `pos` with an immediately-following
	/// contiguous tombstone from the same peer (`O(1)` reverse-backspace optimization).
	pub(crate) fn try_coalesce_tombstone_right(&mut self, pos: RunPos) {
		if !can_coalesce_tombstone_at(&self.nodes[pos.leaf as usize].as_leaf().runs, pos.index) {
			return;
		}

		let removed_id = {
			let leaf = self.nodes[pos.leaf as usize].as_leaf_mut();
			let right = leaf.runs.remove(pos.index + 1);
			let right_len = right.clock_len();

			if let RunKind::Text { byte_len, .. } = &mut leaf.runs[pos.index].kind {
				*byte_len += right_len;
			}

			right.op_id
		};

		self.op_index.remove(&removed_id);
	}

	/// Recompute metrics from `node_idx` up to the root in `O(log runs)`.
	pub(crate) fn bubble_metrics(&mut self, mut child_idx: u32) {
		loop {
			let parent_idx = self.nodes[child_idx as usize].parent();

			if parent_idx == NONE_INDEX {
				return;
			}

			let child_metrics = self.nodes[child_idx as usize].metrics();
			let internal = self.nodes[parent_idx as usize].as_internal_mut();

			if let Some(slot) = internal.children.iter().position(|&c| c == child_idx) {
				internal.weights[slot] = child_metrics;
			}

			internal.metrics = internal
				.weights
				.iter()
				.copied()
				.fold(Metrics::default(), Metrics::add);

			child_idx = parent_idx;
		}
	}

	fn split_leaf(&mut self, left_idx: u32) -> LeafSplit {
		let right_idx = self.nodes.len() as u32;
		let (right_runs, left_metrics, right_metrics, old_next, parent_idx, left_len) = {
			let left = self.nodes[left_idx as usize].as_leaf_mut();
			let mid = left.runs.len() / 2;
			let right_runs = left.runs.split_off(mid);
			let left_m = sum_run_metrics(&left.runs);
			let right_m = sum_run_metrics(&right_runs);
			left.metrics = left_m;
			let old_next = left.next;
			left.next = right_idx;
			(right_runs, left_m, right_m, old_next, left.parent, mid)
		};

		for run in &right_runs {
			self.op_index.insert(run.op_id, right_idx);
		}

		if old_next == NONE_INDEX {
			self.last_leaf = right_idx;
		} else {
			self.nodes[old_next as usize].as_leaf_mut().prev = right_idx;
		}

		self.nodes.push(BTreeNode::Leaf(LeafNode {
			runs: right_runs,
			metrics: right_metrics,
			prev: left_idx,
			next: old_next,
			parent: parent_idx,
		}));

		self.insert_into_parent(parent_idx, left_idx, left_metrics, right_idx, right_metrics);

		LeafSplit {
			right_leaf: right_idx,
			left_len,
		}
	}

	fn insert_into_parent(
		&mut self,
		parent_idx: u32,
		left_idx: u32,
		left_metrics: Metrics,
		right_idx: u32,
		right_metrics: Metrics,
	) {
		if parent_idx == NONE_INDEX {
			let new_root = self.nodes.len() as u32;
			self.nodes.push(BTreeNode::Internal(InternalNode {
				children: vec![left_idx, right_idx],
				weights: vec![left_metrics, right_metrics],
				metrics: left_metrics.add(right_metrics),
				parent: NONE_INDEX,
			}));
			self.nodes[left_idx as usize].set_parent(new_root);
			self.nodes[right_idx as usize].set_parent(new_root);
			self.root = new_root;
			return;
		}

		let needs_split = {
			let internal = self.nodes[parent_idx as usize].as_internal_mut();
			let pos = internal
				.children
				.iter()
				.position(|&c| c == left_idx)
				.expect("child missing from parent");

			internal.weights[pos] = left_metrics;
			internal.children.insert(pos + 1, right_idx);
			internal.weights.insert(pos + 1, right_metrics);
			internal.metrics = internal
				.weights
				.iter()
				.copied()
				.fold(Metrics::default(), Metrics::add);

			internal.children.len() > INTERNAL_MAX
		};

		if needs_split {
			self.split_internal(parent_idx);
		} else {
			self.bubble_metrics(parent_idx);
		}
	}

	fn split_internal(&mut self, left_idx: u32) {
		let right_idx = self.nodes.len() as u32;
		let (right_children, right_weights, left_metrics, right_metrics, grand_parent) = {
			let left = self.nodes[left_idx as usize].as_internal_mut();
			let mid = left.children.len() / 2;
			let r_children = left.children.split_off(mid);
			let r_weights = left.weights.split_off(mid);
			let left_m = left
				.weights
				.iter()
				.copied()
				.fold(Metrics::default(), Metrics::add);
			let right_m = r_weights
				.iter()
				.copied()
				.fold(Metrics::default(), Metrics::add);
			left.metrics = left_m;

			(r_children, r_weights, left_m, right_m, left.parent)
		};

		for &child in &right_children {
			self.nodes[child as usize].set_parent(right_idx);
		}

		self.nodes.push(BTreeNode::Internal(InternalNode {
			children: right_children,
			weights: right_weights,
			metrics: right_metrics,
			parent: grand_parent,
		}));

		self.insert_into_parent(
			grand_parent,
			left_idx,
			left_metrics,
			right_idx,
			right_metrics,
		);
	}
}

struct LeafSplit {
	right_leaf: u32,
	left_len: usize,
}

fn sum_run_metrics(runs: &[Run]) -> Metrics {
	runs.iter()
		.map(Metrics::from_run)
		.fold(Metrics::default(), Metrics::add)
}

fn choose_child_for_byte(internal: &InternalNode, remaining: &mut u32) -> u32 {
	for (idx, weight) in internal.weights.iter().enumerate() {
		if *remaining < weight.live_bytes {
			return internal.children[idx];
		}

		*remaining -= weight.live_bytes;
	}

	*internal.children.last().expect("non-empty internal node")
}

fn find_run_for_byte(leaf: &LeafNode, mut remaining: u32) -> (usize, u32) {
	for (index, run) in leaf.runs.iter().enumerate() {
		let live = run.live_bytes();

		if remaining < live {
			return (index, remaining);
		}

		remaining -= live;
	}

	(leaf.runs.len(), 0)
}

fn can_coalesce_tombstone_at(runs: &[Run], index: usize) -> bool {
	if index + 1 >= runs.len() {
		return false;
	}

	let left = &runs[index];
	let right = &runs[index + 1];

	left.deleted
		&& right.deleted
		&& matches!(left.kind, RunKind::Text { .. })
		&& matches!(right.kind, RunKind::Text { .. })
		&& left.op_id.peer == right.op_id.peer
		&& left.op_id.advance(left.clock_len()) == right.op_id
		&& left.origin_right == right.origin_right
}
