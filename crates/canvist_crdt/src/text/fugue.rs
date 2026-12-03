//! `FugueMax` sequence integration and local text/embed/split editing.

use std::cmp::Ordering;

use crate::peer::NodeId;
use crate::peer::OpId;
use crate::peer::PeerTable;
use crate::text::LocalDeleteOutcome;
use crate::text::LocalInsertOutcome;
use crate::text::Run;
use crate::text::RunKind;
use crate::text::RunPos;
use crate::text::TextStream;
use crate::value::Value;

/// Insert UTF-8 `text` locally at live byte offset `byte_offset` in the whole stream.
pub(crate) fn local_insert_text(
	stream: &mut TextStream,
	byte_offset: usize,
	op_id: OpId,
	text: &str,
) -> LocalInsertOutcome {
	local_insert_text_in_slice(stream, None, byte_offset, op_id, text)
}

/// Insert UTF-8 `text` locally at slice-relative live byte offset `local_offset`
/// within the slice starting after `slice_start` (`None` for the head block).
///
/// Coalesces sequential typing into the preceding run in `O(1)` when possible
/// (without touching `op_index` or allocating new runs).
pub(crate) fn local_insert_text_in_slice(
	stream: &mut TextStream,
	slice_start: Option<OpId>,
	local_offset: usize,
	op_id: OpId,
	text: &str,
) -> LocalInsertOutcome {
	let (buf_offset, byte_len) = stream.push_text_bytes(text);

	// Fast path: append at end of an unsplit stream when last run is contiguous.
	if slice_start.is_none()
		&& !stream.has_split_markers()
		&& local_offset == stream.live_len()
		&& try_fast_append(stream, op_id, buf_offset, byte_len)
	{
		let prev_origin_left = OpId::new(op_id.peer, op_id.clock - 1);

		return LocalInsertOutcome {
			origin_left: prev_origin_left,
			origin_right: OpId::ROOT,
		};
	}

	let (insert_pos, origin_left, origin_right) =
		prepare_slice_insert_point(stream, slice_start, local_offset);

	// Coalesce into immediately preceding live run when contiguous in both clock and buffer.
	if try_coalesce_left(
		stream,
		insert_pos,
		op_id,
		origin_left,
		origin_right,
		buf_offset,
		byte_len,
	) {
		return LocalInsertOutcome {
			origin_left,
			origin_right,
		};
	}

	let run = Run {
		op_id,
		origin_left,
		origin_right,
		deleted: false,
		kind: RunKind::Text {
			buf_offset,
			byte_len,
		},
	};
	stream.insert_run_at(insert_pos, run);

	LocalInsertOutcome {
		origin_left,
		origin_right,
	}
}

/// Insert an inline embed locally at live byte offset `byte_offset`.
pub(crate) fn local_insert_embed(
	stream: &mut TextStream,
	byte_offset: usize,
	op_id: OpId,
	kind: u16,
	attrs: Value,
) -> LocalInsertOutcome {
	local_insert_embed_in_slice(stream, None, byte_offset, op_id, kind, attrs)
}

/// Insert an inline embed locally at `local_offset` inside `slice_start`'s slice.
pub(crate) fn local_insert_embed_in_slice(
	stream: &mut TextStream,
	slice_start: Option<OpId>,
	local_offset: usize,
	op_id: OpId,
	kind: u16,
	attrs: Value,
) -> LocalInsertOutcome {
	let (insert_pos, origin_left, origin_right) =
		prepare_slice_insert_point(stream, slice_start, local_offset);
	let run = Run {
		op_id,
		origin_left,
		origin_right,
		deleted: false,
		kind: RunKind::Embed {
			kind,
			attrs: Box::new(attrs),
		},
	};
	stream.insert_run_at(insert_pos, run);

	LocalInsertOutcome {
		origin_left,
		origin_right,
	}
}

/// Insert a first-class [`RunKind::SplitMarker`] locally at live byte offset `byte_offset`.
pub(crate) fn local_insert_split(
	stream: &mut TextStream,
	byte_offset: usize,
	op_id: OpId,
	next_block: NodeId,
) -> LocalInsertOutcome {
	local_insert_split_in_slice(stream, None, byte_offset, op_id, next_block)
}

/// Insert a first-class [`RunKind::SplitMarker`] locally at `local_offset` inside
/// `slice_start`'s slice.
pub(crate) fn local_insert_split_in_slice(
	stream: &mut TextStream,
	slice_start: Option<OpId>,
	local_offset: usize,
	op_id: OpId,
	next_block: NodeId,
) -> LocalInsertOutcome {
	let (insert_pos, origin_left, origin_right) =
		prepare_slice_insert_point(stream, slice_start, local_offset);
	let run = Run {
		op_id,
		origin_left,
		origin_right,
		deleted: false,
		kind: RunKind::SplitMarker { next_block },
	};
	stream.insert_run_at(insert_pos, run);

	LocalInsertOutcome {
		origin_left,
		origin_right,
	}
}

fn try_fast_append(stream: &mut TextStream, op_id: OpId, buf_offset: u32, byte_len: u32) -> bool {
	let leaf_idx = stream.last_leaf;
	let can_coalesce = {
		let leaf = stream.nodes[leaf_idx as usize].as_leaf();

		let Some(last) = leaf.runs.last() else {
			return false;
		};

		is_contiguous_tail_text(last, op_id, buf_offset)
	};

	if !can_coalesce {
		return false;
	}

	let index = stream.nodes[leaf_idx as usize].as_leaf().runs.len() - 1;
	stream.extend_text_run_in_place(
		RunPos {
			leaf: leaf_idx,
			index,
		},
		byte_len,
	);

	true
}

fn is_contiguous_tail_text(last: &Run, op_id: OpId, buf_offset: u32) -> bool {
	match last.kind {
		RunKind::Text {
			buf_offset: prev_off,
			byte_len: prev_len,
		} => {
			!last.deleted
				&& last.op_id.peer == op_id.peer
				&& last.op_id.advance(prev_len) == op_id
				&& prev_off + prev_len == buf_offset
				&& last.origin_right.is_root()
		}
		RunKind::Embed { .. } | RunKind::SplitMarker { .. } => false,
	}
}

fn try_coalesce_left(
	stream: &mut TextStream,
	insert_pos: RunPos,
	op_id: OpId,
	origin_left: OpId,
	origin_right: OpId,
	buf_offset: u32,
	byte_len: u32,
) -> bool {
	if insert_pos.index == 0 {
		return false;
	}

	let prev_pos = RunPos {
		leaf: insert_pos.leaf,
		index: insert_pos.index - 1,
	};
	let prev = &stream.nodes[prev_pos.leaf as usize].as_leaf().runs[prev_pos.index];

	if !is_coalesceable_left_run(prev, op_id, origin_left, origin_right, buf_offset) {
		return false;
	}

	stream.extend_text_run_in_place(prev_pos, byte_len);

	true
}

fn is_coalesceable_left_run(
	prev: &Run,
	op_id: OpId,
	origin_left: OpId,
	origin_right: OpId,
	buf_offset: u32,
) -> bool {
	match prev.kind {
		RunKind::Text {
			buf_offset: prev_off,
			byte_len: prev_len,
		} => {
			!prev.deleted
				&& prev.op_id.peer == op_id.peer
				&& prev.op_id.advance(prev_len) == op_id
				&& prev.end_op_id() == origin_left
				&& prev.origin_right == origin_right
				&& prev_off + prev_len == buf_offset
		}
		RunKind::Embed { .. } | RunKind::SplitMarker { .. } => false,
	}
}

fn prepare_slice_insert_point(
	stream: &mut TextStream,
	slice_start: Option<OpId>,
	local_offset: usize,
) -> (RunPos, OpId, OpId) {
	let (mut leaf_idx, mut index, inner) = seek_slice_byte(stream, slice_start, local_offset);

	if inner > 0 {
		let right_pos = stream.split_run_at(
			RunPos {
				leaf: leaf_idx,
				index,
			},
			inner,
		);
		leaf_idx = right_pos.leaf;
		index = right_pos.index;
	}

	let origin_left = stream
		.prev_run_before(leaf_idx, index)
		.map_or(OpId::ROOT, |prev| {
			stream.nodes[prev.leaf as usize].as_leaf().runs[prev.index].end_op_id()
		});

	let origin_right = stream
		.normalize_pos(leaf_idx, index)
		.map_or(OpId::ROOT, |next| {
			stream.nodes[next.leaf as usize].as_leaf().runs[next.index].op_id
		});

	(
		RunPos {
			leaf: leaf_idx,
			index,
		},
		origin_left,
		origin_right,
	)
}

/// Locate `(leaf, index, inner_byte)` for `local_offset` inside `slice_start`'s
/// slice, never crossing a live `SplitMarker` boundary.
fn seek_slice_byte(
	stream: &TextStream,
	slice_start: Option<OpId>,
	local_offset: usize,
) -> (u32, usize, u32) {
	if slice_start.is_none() && !stream.has_split_markers() {
		return stream.seek_live_byte(local_offset);
	}

	let start_pos = match slice_start {
		None => stream.normalize_pos(stream.first_leaf, 0),
		Some(marker_id) => {
			let Some((pos, _)) = stream.find_op(marker_id) else {
				let last = stream.last_leaf;
				let count = stream.nodes[last as usize].as_leaf().runs.len();

				return (last, count, 0);
			};
			let leaf_len = stream.nodes[pos.leaf as usize].as_leaf().runs.len();

			if pos.index + 1 < leaf_len {
				Some(RunPos {
					leaf: pos.leaf,
					index: pos.index + 1,
				})
			} else {
				stream.normalize_pos(stream.nodes[pos.leaf as usize].as_leaf().next, 0)
			}
		}
	};

	let mut remaining = local_offset as u32;
	let mut current = start_pos;

	while let Some(pos) = current {
		let leaf = stream.nodes[pos.leaf as usize].as_leaf();
		let run = &leaf.runs[pos.index];

		if !run.deleted && matches!(run.kind, RunKind::SplitMarker { .. }) {
			return (pos.leaf, pos.index, 0);
		}

		if remaining == 0 {
			return (pos.leaf, pos.index, 0);
		}

		let live = run.live_bytes();

		if remaining < live {
			return (pos.leaf, pos.index, remaining);
		}

		remaining -= live;
		current = stream.next_pos(pos);
	}

	let last = stream.last_leaf;
	let count = stream.nodes[last as usize].as_leaf().runs.len();

	(last, count, 0)
}

/// Integrate a remote run using `FugueMax` / YATA conflict resolution.
///
/// Guarantees Strong Eventual Consistency (identical final text regardless of
/// delivery order) and maximal non-interleaving of concurrent insertions.
pub(crate) fn integrate_run(stream: &mut TextStream, run: Run, peers: &PeerTable) -> bool {
	integrate_run_at_offset(stream, run, peers, false).is_some()
}

/// Integrate a remote run and, when `compute_offset` is true, return the exact
/// stream-wide live UTF-8 byte offset where it landed in `O(log runs)`.
pub(crate) fn integrate_run_at_offset(
	stream: &mut TextStream,
	run: Run,
	peers: &PeerTable,
	compute_offset: bool,
) -> Option<usize> {
	if stream.find_op(run.op_id).is_some() {
		return None;
	}

	let insert_pos = if let Some(fast) = try_right_boundary_fast_path(stream, &run, peers) {
		fast
	} else {
		let (scan_start, my_left_order) = resolve_left_boundary(stream, run.origin_left);
		let my_right_order = resolve_right_order(stream, run.origin_right);
		scan_fugue_position(
			stream,
			scan_start,
			my_left_order,
			my_right_order,
			&run,
			peers,
		)
	};

	let live_offset = if compute_offset {
		stream.live_byte_of_pos(insert_pos, 0)
	} else {
		0
	};

	// Coalesce contiguous remote appends in place when safe.
	if let RunKind::Text {
		buf_offset,
		byte_len,
	} = run.kind
		&& !run.deleted
		&& try_coalesce_left(
			stream,
			insert_pos,
			run.op_id,
			run.origin_left,
			run.origin_right,
			buf_offset,
			byte_len,
		) {
		return Some(live_offset);
	}

	stream.insert_run_at(insert_pos, run);

	Some(live_offset)
}

/// Fast path for streams receiving many concurrent insertions with identical
/// `(origin_left, origin_right)` (such as 100,000+ peers appending at the same
/// position): checks the run immediately before `origin_right` in `O(1)`.
fn try_right_boundary_fast_path(
	stream: &TextStream,
	run: &Run,
	peers: &PeerTable,
) -> Option<RunPos> {
	let right_insert_pos = if run.origin_right.is_root() {
		let leaf = stream.last_leaf;
		let count = stream.nodes[leaf as usize].as_leaf().runs.len();

		RunPos { leaf, index: count }
	} else {
		let (pos, inner) = stream.find_op(run.origin_right)?;

		if inner > 0 {
			return None;
		}

		pos
	};

	let prev_pos = stream.prev_run_before(right_insert_pos.leaf, right_insert_pos.index)?;
	let prev = &stream.nodes[prev_pos.leaf as usize].as_leaf().runs[prev_pos.index];

	if prev.origin_left == run.origin_left
		&& prev.origin_right == run.origin_right
		&& peers.cmp_op_id(prev.op_id, run.op_id) == Ordering::Less
	{
		return Some(RunPos {
			leaf: prev_pos.leaf,
			index: prev_pos.index + 1,
		});
	}

	None
}

fn resolve_left_boundary(stream: &mut TextStream, origin_left: OpId) -> (RunPos, u32) {
	if origin_left.is_root() {
		return (
			RunPos {
				leaf: stream.first_leaf,
				index: 0,
			},
			0,
		);
	}

	let Some((pos, inner)) = stream.find_op(origin_left) else {
		// Defensive fallback if an origin was GC'd before an out-of-order op arrived.
		return (
			RunPos {
				leaf: stream.first_leaf,
				index: 0,
			},
			0,
		);
	};

	let clock_len = stream.nodes[pos.leaf as usize].as_leaf().runs[pos.index].clock_len();

	// If `origin_left` points into the middle of a coalesced run, split after it.
	let after_pos = if inner + 1 < clock_len {
		stream.split_run_at(pos, inner + 1)
	} else {
		RunPos {
			leaf: pos.leaf,
			index: pos.index + 1,
		}
	};

	let order = stream.total_order_of_pos(after_pos, 0);

	(after_pos, order)
}

fn resolve_right_order(stream: &TextStream, origin_right: OpId) -> u32 {
	if origin_right.is_root() {
		return u32::MAX;
	}

	let Some((pos, inner)) = stream.find_op(origin_right) else {
		return u32::MAX;
	};

	stream.total_order_of_pos(pos, inner)
}

fn scan_fugue_position(
	stream: &TextStream,
	start: RunPos,
	my_left_order: u32,
	my_right_order: u32,
	new_run: &Run,
	peers: &PeerTable,
) -> RunPos {
	let mut dest = start;
	let mut current = stream.normalize_pos(start.leaf, start.index);
	let mut pos_order = my_left_order;

	while let Some(pos) = current {
		if pos_order >= my_right_order {
			break;
		}

		// Skip an entire leaf in O(1) when its last run is a smaller sibling with identical origins.
		if let Some((next_order, next_dest, next_pos)) =
			try_leaf_skip(stream, pos, pos_order, my_right_order, new_run, peers)
		{
			pos_order = next_order;
			dest = next_dest;
			current = next_pos;

			continue;
		}

		let run = &stream.nodes[pos.leaf as usize].as_leaf().runs[pos.index];

		if should_insert_before_run(stream, run, my_left_order, my_right_order, new_run, peers) {
			break;
		}

		pos_order += run.clock_len();
		dest = RunPos {
			leaf: pos.leaf,
			index: pos.index + 1,
		};
		current = stream.next_pos(pos);
	}

	dest
}

fn try_leaf_skip(
	stream: &TextStream,
	pos: RunPos,
	pos_order: u32,
	my_right_order: u32,
	new_run: &Run,
	peers: &PeerTable,
) -> Option<(u32, RunPos, Option<RunPos>)> {
	if pos.index != 0 {
		return None;
	}

	let leaf = stream.nodes[pos.leaf as usize].as_leaf();
	let last = leaf.runs.last()?;

	let can_skip = pos_order.saturating_add(leaf.metrics.total_units) <= my_right_order
		&& last.origin_left == new_run.origin_left
		&& last.origin_right == new_run.origin_right
		&& peers.cmp_op_id(last.op_id, new_run.op_id) == Ordering::Less;

	if !can_skip {
		return None;
	}

	let next_order = pos_order + leaf.metrics.total_units;
	let next_dest = RunPos {
		leaf: pos.leaf,
		index: leaf.runs.len(),
	};
	let next_pos = stream.normalize_pos(leaf.next, 0);

	Some((next_order, next_dest, next_pos))
}

fn should_insert_before_run(
	stream: &TextStream,
	run: &Run,
	my_left_order: u32,
	my_right_order: u32,
	new_run: &Run,
	peers: &PeerTable,
) -> bool {
	let curr_left_order = order_after_op(stream, run.origin_left);

	if curr_left_order < my_left_order {
		return true;
	}

	if curr_left_order > my_left_order {
		return false;
	}

	let curr_right_order = resolve_right_order(stream, run.origin_right);

	match curr_right_order.cmp(&my_right_order) {
		Ordering::Greater => true,
		Ordering::Equal => peers.cmp_op_id(new_run.op_id, run.op_id) == Ordering::Less,
		Ordering::Less => false,
	}
}

fn order_after_op(stream: &TextStream, op_id: OpId) -> u32 {
	if op_id.is_root() {
		return 0;
	}

	let Some((pos, inner)) = stream.find_op(op_id) else {
		return 0;
	};

	stream.total_order_of_pos(pos, inner) + 1
}

/// Locally delete `byte_len` live UTF-8 bytes starting at `byte_offset`.
pub(crate) fn local_delete_bytes(
	stream: &mut TextStream,
	byte_offset: usize,
	byte_len: usize,
) -> LocalDeleteOutcome {
	local_delete_bytes_in_slice(stream, None, byte_offset, byte_len)
}

/// Locally delete `byte_len` live UTF-8 bytes inside `slice_start`'s slice
/// starting at `local_offset`, never crossing a live `SplitMarker`.
pub(crate) fn local_delete_bytes_in_slice(
	stream: &mut TextStream,
	slice_start: Option<OpId>,
	local_offset: usize,
	byte_len: usize,
) -> LocalDeleteOutcome {
	let mut outcome = LocalDeleteOutcome::default();

	if byte_len == 0 {
		return outcome;
	}

	let (slice_lo, _) = stream.slice_byte_range(slice_start);
	let mut remaining = byte_len as u32;
	let (mut leaf_idx, mut index, mut inner) = seek_slice_byte(stream, slice_start, local_offset);
	let mut current_offset = slice_lo + local_offset;

	while remaining > 0 {
		let Some(pos) = stream.normalize_pos(leaf_idx, index) else {
			break;
		};

		let hit_split = {
			let run = &stream.nodes[pos.leaf as usize].as_leaf().runs[pos.index];
			!run.deleted && matches!(run.kind, RunKind::SplitMarker { .. })
		};

		if hit_split {
			break;
		}

		let consumed = delete_one_local_run(
			stream,
			pos,
			&mut inner,
			remaining,
			current_offset,
			&mut outcome,
		);
		remaining = remaining.saturating_sub(consumed.live_deleted);
		current_offset += consumed.live_deleted as usize;
		leaf_idx = consumed.next_pos.leaf;
		index = consumed.next_pos.index;
	}

	outcome
}

struct DeletedStep {
	live_deleted: u32,
	next_pos: RunPos,
}

fn delete_one_local_run(
	stream: &mut TextStream,
	mut pos: RunPos,
	inner: &mut u32,
	remaining: u32,
	current_offset: usize,
	outcome: &mut LocalDeleteOutcome,
) -> DeletedStep {
	let (live, run_is_text) = {
		let run = &stream.nodes[pos.leaf as usize].as_leaf().runs[pos.index];

		(run.live_bytes(), matches!(run.kind, RunKind::Text { .. }))
	};

	if live == 0 {
		*inner = 0;

		return DeletedStep {
			live_deleted: 0,
			next_pos: RunPos {
				leaf: pos.leaf,
				index: pos.index + 1,
			},
		};
	}

	if run_is_text && *inner > 0 {
		pos = stream.split_run_at(pos, *inner);
		*inner = 0;
	}

	let run_live = stream.nodes[pos.leaf as usize].as_leaf().runs[pos.index].live_bytes();

	if run_is_text && remaining < run_live {
		let _right = stream.split_run_at(pos, remaining);
	}

	let (run_id, actual_live, actual_clock, deleted_item) = extract_run_delete_info(stream, pos);

	if stream.mark_run_deleted(pos) {
		outcome.deleted_spans.push((run_id, actual_clock));

		if let Some(item) = deleted_item {
			outcome.removed_items.push((run_id, current_offset, item));
		}

		stream.try_coalesce_tombstone_right(pos);
	}

	DeletedStep {
		live_deleted: actual_live,
		next_pos: RunPos {
			leaf: pos.leaf,
			index: pos.index + 1,
		},
	}
}

fn extract_run_delete_info(
	stream: &TextStream,
	pos: RunPos,
) -> (OpId, u32, u32, Option<crate::text::RemovedInline>) {
	let run = &stream.nodes[pos.leaf as usize].as_leaf().runs[pos.index];
	let item = match &run.kind {
		RunKind::Text { .. } => {
			let text = stream.run_str(run);

			(!text.is_empty()).then(|| crate::text::RemovedInline::Text(text.to_owned()))
		}
		RunKind::Embed { kind, attrs } => {
			Some(crate::text::RemovedInline::Embed {
				kind: *kind,
				attrs: attrs.clone(),
			})
		}
		RunKind::SplitMarker { .. } => None,
	};

	(run.op_id, run.live_bytes(), run.clock_len(), item)
}

/// Delete `clock_len` logical units starting at `start_id` (idempotent).
pub(crate) fn delete_range_by_id(
	stream: &mut TextStream,
	start_id: OpId,
	mut remaining: u32,
) -> bool {
	let mut cursor = start_id;
	let mut changed = false;

	while remaining > 0 {
		let Some((mut pos, inner)) = stream.find_op(cursor) else {
			break;
		};

		let is_text = matches!(
			stream.nodes[pos.leaf as usize].as_leaf().runs[pos.index].kind,
			RunKind::Text { .. }
		);

		if is_text && inner > 0 {
			pos = stream.split_run_at(pos, inner);
		}

		let available = stream.nodes[pos.leaf as usize].as_leaf().runs[pos.index].clock_len();
		let step = remaining.min(available);

		if is_text && step < available {
			let _right = stream.split_run_at(pos, step);
		}

		if stream.mark_run_deleted(pos) {
			changed = true;
			stream.try_coalesce_tombstone_right(pos);
		}

		cursor = cursor.advance(step);
		remaining -= step;
	}

	changed
}
