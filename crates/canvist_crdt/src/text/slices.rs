//! Relative anchors, Notion-style `SplitMarker` block slicing, Peritext rich-text
//! marks, canonical snapshot coalescing, and live/epoch tombstone compaction.

use crate::peer::NONE_INDEX;
use crate::peer::OpId;
use crate::peer::PeerIdx;
use crate::peer::PeerTable;
use crate::text::Anchor;
use crate::text::Bias;
use crate::text::EMBED_CHAR;
use crate::text::EMBED_UTF8_BYTES;
use crate::text::MarkSpan;
use crate::text::ResolvedEmbed;
use crate::text::ResolvedMark;
use crate::text::Run;
use crate::text::RunKind;
use crate::text::RunPos;
use crate::text::TextStream;
use crate::text::btree::BTreeNode;

/// Resolve a live UTF-8 byte offset to a stable relative [`Anchor`].
pub(crate) fn anchor_at_offset(stream: &TextStream, byte_offset: usize, bias: Bias) -> Anchor {
	let total = stream.live_len();

	if total == 0 || byte_offset == 0 {
		return anchor_at_start(stream, bias);
	}

	if byte_offset >= total {
		return anchor_at_end(stream, bias);
	}

	let lookup = match bias {
		Bias::Right => byte_offset - 1,
		Bias::Left => byte_offset,
	};
	let (leaf, index, inner) = stream.seek_live_byte(lookup);
	let run = &stream.nodes[leaf as usize].as_leaf().runs[index];
	let op_offset = if matches!(run.kind, RunKind::Text { .. }) {
		inner
	} else {
		0
	};

	Anchor::new(run.op_id.advance(op_offset), bias)
}

/// Resolve a slice-relative live UTF-8 byte offset inside `slice_start`'s slice
/// to a stable [`Anchor`] that stays strictly inside the slice's `SplitMarker`
/// boundaries.
pub(crate) fn anchor_at_slice_offset(
	stream: &TextStream,
	slice_start: Option<OpId>,
	local_offset: usize,
	bias: Bias,
) -> Anchor {
	if slice_start.is_none() && !stream.has_split_markers() {
		return anchor_at_offset(stream, local_offset, bias);
	}

	let (slice_lo, slice_hi) = slice_byte_range(stream, slice_start);
	let slice_len = slice_hi - slice_lo;

	if slice_len == 0 || local_offset == 0 {
		return anchor_at_slice_start(stream, slice_start, slice_len, bias);
	}

	if local_offset >= slice_len {
		return anchor_at_slice_end(stream, slice_start, slice_hi, bias);
	}

	anchor_at_offset(stream, slice_lo + local_offset, bias)
}

fn anchor_at_slice_start(
	stream: &TextStream,
	slice_start: Option<OpId>,
	slice_len: usize,
	bias: Bias,
) -> Anchor {
	if bias == Bias::Right || slice_len == 0 {
		return match slice_start {
			Some(marker_id) => Anchor::new(marker_id, Bias::Right),
			None => Anchor::START,
		};
	}

	let mut cur = resolve_slice_start_pos(stream, slice_start);

	while let Some(step) = cur {
		let run = &stream.nodes[step.leaf as usize].as_leaf().runs[step.index];

		if !run.deleted && matches!(run.kind, RunKind::SplitMarker { .. }) {
			break;
		}

		if run.live_bytes() > 0 {
			return Anchor::new(run.op_id, Bias::Left);
		}

		cur = stream.next_pos(step);
	}

	match slice_start {
		Some(marker_id) => Anchor::new(marker_id, Bias::Right),
		None => Anchor::START,
	}
}

fn anchor_at_slice_end(
	stream: &TextStream,
	slice_start: Option<OpId>,
	slice_hi: usize,
	bias: Bias,
) -> Anchor {
	if bias == Bias::Left {
		return match next_split_marker(stream, slice_start) {
			Some(marker_id) => Anchor::new(marker_id, Bias::Left),
			None => Anchor::END,
		};
	}

	if slice_hi == 0 {
		return match slice_start {
			Some(marker_id) => Anchor::new(marker_id, Bias::Right),
			None => Anchor::START,
		};
	}

	anchor_at_offset(stream, slice_hi, Bias::Right)
}

fn anchor_at_start(stream: &TextStream, bias: Bias) -> Anchor {
	if bias == Bias::Right {
		return Anchor::START;
	}

	let mut cur = stream.normalize_pos(stream.first_leaf, 0);

	while let Some(step) = cur {
		let run = &stream.nodes[step.leaf as usize].as_leaf().runs[step.index];

		if run.live_bytes() > 0 {
			return Anchor::new(run.op_id, Bias::Left);
		}

		cur = stream.next_pos(step);
	}

	Anchor::START
}

fn anchor_at_end(stream: &TextStream, bias: Bias) -> Anchor {
	if bias == Bias::Left {
		return Anchor::END;
	}

	let mut leaf = stream.last_leaf;

	while leaf != NONE_INDEX {
		let leaf_node = stream.nodes[leaf as usize].as_leaf();

		if let Some(run) = leaf_node.runs.iter().rev().find(|r| r.live_bytes() > 0) {
			return Anchor::new(run.end_op_id(), Bias::Right);
		}

		leaf = leaf_node.prev;
	}

	Anchor::END
}

/// Resolve a stable [`Anchor`] back to its current live UTF-8 byte offset.
pub(crate) fn offset_of_anchor(stream: &TextStream, anchor: Anchor) -> usize {
	if anchor.op_id.is_root() {
		return boundary_offset(stream, anchor.bias);
	}

	let Some((pos, inner)) = stream.find_op(anchor.op_id) else {
		return boundary_offset(stream, anchor.bias);
	};

	let run = &stream.nodes[pos.leaf as usize].as_leaf().runs[pos.index];

	if run.deleted {
		return stream.live_byte_of_pos(pos, 0);
	}

	let extra = match (anchor.bias, &run.kind) {
		(Bias::Left, RunKind::Text { .. }) => inner,
		(Bias::Right, RunKind::Text { .. }) => inner + 1,
		(Bias::Right, RunKind::Embed { .. }) => EMBED_UTF8_BYTES,
		(Bias::Left, RunKind::Embed { .. }) | (_, RunKind::SplitMarker { .. }) => 0,
	};

	stream.live_byte_of_pos(pos, extra)
}

fn boundary_offset(stream: &TextStream, bias: Bias) -> usize {
	match bias {
		Bias::Right => 0,
		Bias::Left => stream.live_len(),
	}
}

fn resolve_slice_start_pos(stream: &TextStream, slice_start: Option<OpId>) -> Option<RunPos> {
	match slice_start {
		None => stream.normalize_pos(stream.first_leaf, 0),
		Some(marker_id) => {
			let (pos, _) = stream.find_op(marker_id)?;

			stream.next_pos(pos)
		}
	}
}

/// Compute the live UTF-8 byte range `[start, end)` belonging to the block slice
/// starting right after `slice_start` (or `0` for the head block).
///
/// Runs in `O(1)` for unsplit streams and skips marker-free B+ tree leaves in `O(1)`.
pub(crate) fn slice_byte_range(stream: &TextStream, slice_start: Option<OpId>) -> (usize, usize) {
	if slice_start.is_none() && !stream.has_split_markers() {
		return (0, stream.live_len());
	}

	let Some((mut current, start_byte)) = resolve_slice_start_with_byte(stream, slice_start) else {
		let total = stream.live_len();

		return (total, total);
	};

	let mut bytes = start_byte;

	while let Some(pos) = current {
		let leaf = stream.nodes[pos.leaf as usize].as_leaf();

		// Skip entire leaf in O(1) when starting at index 0 with zero split markers.
		if pos.index == 0 && leaf.metrics.split_markers == 0 {
			bytes += leaf.metrics.live_bytes as usize;
			current = stream.normalize_pos(leaf.next, 0);

			continue;
		}

		let run = &leaf.runs[pos.index];

		if !run.deleted && matches!(run.kind, RunKind::SplitMarker { .. }) {
			return (start_byte, bytes);
		}

		bytes += run.live_bytes() as usize;
		current = stream.next_pos(pos);
	}

	(start_byte, bytes)
}

/// Return the [`OpId`] of the first live `SplitMarker` terminating the slice
/// starting at `slice_start`, if any.
pub(crate) fn next_split_marker(stream: &TextStream, slice_start: Option<OpId>) -> Option<OpId> {
	if !stream.has_split_markers() {
		return None;
	}

	let mut current = resolve_slice_start_pos(stream, slice_start);

	while let Some(pos) = current {
		let leaf = stream.nodes[pos.leaf as usize].as_leaf();

		if pos.index == 0 && leaf.metrics.split_markers == 0 {
			current = stream.normalize_pos(leaf.next, 0);

			continue;
		}

		let run = &leaf.runs[pos.index];

		if !run.deleted && matches!(run.kind, RunKind::SplitMarker { .. }) {
			return Some(run.op_id);
		}

		current = stream.next_pos(pos);
	}

	None
}

fn resolve_slice_start_with_byte(
	stream: &TextStream,
	slice_start: Option<OpId>,
) -> Option<(Option<RunPos>, usize)> {
	match slice_start {
		None => Some((stream.normalize_pos(stream.first_leaf, 0), 0)),
		Some(marker_id) => {
			let (pos, _) = stream.find_op(marker_id)?;
			let byte = stream.live_byte_of_pos(pos, 0);

			Some((stream.next_pos(pos), byte))
		}
	}
}

/// Materialize the live UTF-8 text of the block slice starting at `slice_start`.
pub(crate) fn slice_text(stream: &TextStream, slice_start: Option<OpId>) -> String {
	if slice_start.is_none()
		&& let Some(text) = stream.as_contiguous_str()
	{
		return text.to_owned();
	}

	let Some(start_pos) = resolve_slice_start_pos(stream, slice_start) else {
		return String::new();
	};

	let capacity = if slice_start.is_none() && !stream.has_split_markers() {
		stream.live_len()
	} else {
		0
	};
	let mut output = String::with_capacity(capacity);
	let mut current = Some(start_pos);

	while let Some(pos) = current {
		let run = &stream.nodes[pos.leaf as usize].as_leaf().runs[pos.index];

		if !run.deleted && append_live_run_text(stream, run, &mut output) {
			break;
		}

		current = stream.next_pos(pos);
	}

	output
}

fn append_live_run_text(stream: &TextStream, run: &Run, output: &mut String) -> bool {
	match run.kind {
		RunKind::Text { .. } => {
			output.push_str(stream.run_str(run));

			false
		}
		RunKind::Embed { .. } => {
			output.push(EMBED_CHAR);

			false
		}
		RunKind::SplitMarker { .. } => true,
	}
}

/// Resolve all live inline embeds inside a block slice.
pub(crate) fn slice_embeds(stream: &TextStream, slice_start: Option<OpId>) -> Vec<ResolvedEmbed> {
	let Some(start_pos) = resolve_slice_start_pos(stream, slice_start) else {
		return Vec::new();
	};

	let mut embeds = Vec::new();
	let mut offset = 0usize;
	let mut current = Some(start_pos);

	while let Some(pos) = current {
		let run = &stream.nodes[pos.leaf as usize].as_leaf().runs[pos.index];

		if !run.deleted && collect_live_embed(run, &mut offset, &mut embeds) {
			break;
		}

		current = stream.next_pos(pos);
	}

	embeds
}

fn collect_live_embed(run: &Run, offset: &mut usize, embeds: &mut Vec<ResolvedEmbed>) -> bool {
	match &run.kind {
		RunKind::Text { byte_len, .. } => {
			*offset += *byte_len as usize;

			false
		}
		RunKind::Embed { kind, attrs } => {
			embeds.push(ResolvedEmbed {
				op_id: run.op_id,
				offset: *offset,
				kind: *kind,
				attrs: (**attrs).clone(),
			});
			*offset += EMBED_UTF8_BYTES as usize;

			false
		}
		RunKind::SplitMarker { .. } => true,
	}
}

/// Deterministic total causal order for Peritext mark spans: `(lamport, PeerId, clock)`.
pub(crate) fn cmp_mark_span(
	left: &MarkSpan,
	right: &MarkSpan,
	peers: &PeerTable,
) -> std::cmp::Ordering {
	left.lamport
		.cmp(&right.lamport)
		.then_with(|| peers.cmp_op_id(left.id, right.id))
}

/// Insert a Peritext mark span into `stream.marks` in deterministic causal
/// `(lamport, PeerId, clock)` order.
pub(crate) fn apply_mark(stream: &mut TextStream, mark: MarkSpan, peers: &PeerTable) -> bool {
	let pos = stream
		.marks
		.binary_search_by(|existing| cmp_mark_span(existing, &mark, peers));

	match pos {
		Ok(_) => false,
		Err(insert_at) => {
			stream.marks.insert(insert_at, mark);

			true
		}
	}
}

/// Resolve all active Peritext marks clipped to the block slice starting at `slice_start`.
pub(crate) fn slice_marks(
	stream: &TextStream,
	slice_start: Option<OpId>,
	peers: &PeerTable,
) -> Vec<ResolvedMark> {
	if stream.marks.is_empty() {
		return Vec::new();
	}

	let (slice_lo, slice_hi) = slice_byte_range(stream, slice_start);

	if slice_lo >= slice_hi {
		return Vec::new();
	}

	let mut active_exclusive: Vec<ResolvedMark> = Vec::new();
	let mut active_overlapping: Vec<ResolvedMark> = Vec::new();

	for span in &stream.marks {
		let Some((start, end)) = clip_mark_to_slice(stream, span, slice_lo, slice_hi) else {
			continue;
		};

		if span.allow_overlap {
			apply_overlapping_mark(&mut active_overlapping, span, start, end);
		} else {
			apply_exclusive_mark(&mut active_exclusive, span, start, end);
		}
	}

	active_exclusive.extend(active_overlapping);
	crate::sort::sort_unstable_by(&mut active_exclusive, |left, right| {
		(left.start, left.end, left.kind)
			.cmp(&(right.start, right.end, right.kind))
			.then_with(|| peers.cmp_op_id(left.id, right.id))
	});

	active_exclusive
}

fn clip_mark_to_slice(
	stream: &TextStream,
	span: &MarkSpan,
	slice_lo: usize,
	slice_hi: usize,
) -> Option<(usize, usize)> {
	let raw_start = offset_of_anchor(stream, span.start);
	let raw_end = offset_of_anchor(stream, span.end);

	if raw_start >= raw_end || raw_end <= slice_lo || raw_start >= slice_hi {
		return None;
	}

	let start = raw_start.max(slice_lo) - slice_lo;
	let end = raw_end.min(slice_hi) - slice_lo;

	(start < end).then_some((start, end))
}

fn apply_overlapping_mark(
	marks: &mut Vec<ResolvedMark>,
	span: &MarkSpan,
	start: usize,
	end: usize,
) {
	if span.active {
		marks.push(ResolvedMark {
			id: span.id,
			kind: span.kind,
			attrs: span.attrs.clone(),
			start,
			end,
			expand: span.expand,
			allow_overlap: true,
		});
	} else {
		marks.retain(|existing| {
			!(existing.kind == span.kind
				&& existing.attrs.exact_eq(&span.attrs)
				&& existing.start >= start
				&& existing.end <= end)
		});
	}
}

fn apply_exclusive_mark(marks: &mut Vec<ResolvedMark>, span: &MarkSpan, start: usize, end: usize) {
	let mut next = Vec::with_capacity(marks.len() + 2);

	for existing in marks.drain(..) {
		if existing.kind != span.kind || existing.end <= start || existing.start >= end {
			next.push(existing);

			continue;
		}

		if existing.start < start {
			next.push(ResolvedMark {
				end: start,
				..existing.clone()
			});
		}

		if existing.end > end {
			next.push(ResolvedMark {
				start: end,
				..existing
			});
		}
	}

	if span.active {
		next.push(ResolvedMark {
			id: span.id,
			kind: span.kind,
			attrs: span.attrs.clone(),
			start,
			end,
			expand: span.expand,
			allow_overlap: false,
		});
	}

	*marks = next;
}

/// Produce a canonical, coalesced run list + compacted UTF-8 buffer for
/// deterministic snapshots.
pub(crate) fn canonical_runs(stream: &TextStream) -> (String, Vec<Run>) {
	let mut out_buf = String::with_capacity(stream.live_len());
	let mut runs: Vec<Run> = Vec::with_capacity(stream.run_count());
	canonical_runs_into(stream, &mut out_buf, &mut runs);

	(out_buf, runs)
}

/// Populate caller-owned `out_buf` and `runs` buffers with canonical coalesced
/// runs, avoiding per-stream heap allocations when encoding snapshots.
pub(crate) fn canonical_runs_into(stream: &TextStream, out_buf: &mut String, runs: &mut Vec<Run>) {
	out_buf.clear();
	runs.clear();

	for run in stream.iter_runs() {
		let cloned = clone_run_into_buffer(stream, run, out_buf);

		if try_merge_into_last(runs, &cloned) {
			continue;
		}

		runs.push(cloned);
	}
}

fn clone_run_into_buffer(stream: &TextStream, run: &Run, out_buf: &mut String) -> Run {
	match &run.kind {
		RunKind::Text { byte_len, .. } if run.deleted => {
			Run {
				kind: RunKind::Text {
					buf_offset: 0,
					byte_len: *byte_len,
				},
				..run.clone()
			}
		}
		RunKind::Text { byte_len, .. } => {
			let offset = out_buf.len() as u32;
			out_buf.push_str(stream.run_str(run));

			Run {
				kind: RunKind::Text {
					buf_offset: offset,
					byte_len: *byte_len,
				},
				..run.clone()
			}
		}
		RunKind::Embed { .. } | RunKind::SplitMarker { .. } => run.clone(),
	}
}

fn try_merge_into_last(runs: &mut [Run], next: &Run) -> bool {
	let Some(prev) = runs.last_mut() else {
		return false;
	};

	if !can_canonically_merge(prev, next) {
		return false;
	}

	if let RunKind::Text { byte_len, .. } = &mut prev.kind {
		*byte_len += next.clock_len();
	}

	true
}

/// Runs can only coalesce canonically if they share peer, deletion state,
/// contiguous clocks, identical Fugue right-origin (with `next.origin_left`
/// pointing to `prev`'s end), and adjacent buffer slices when live.
fn can_canonically_merge(prev: &Run, next: &Run) -> bool {
	if prev.deleted != next.deleted || prev.op_id.peer != next.op_id.peer {
		return false;
	}

	if prev.op_id.advance(prev.clock_len()) != next.op_id {
		return false;
	}

	if prev.origin_right != next.origin_right || next.origin_left != prev.end_op_id() {
		return false;
	}

	match (&prev.kind, &next.kind) {
		(
			RunKind::Text {
				buf_offset: prev_off,
				byte_len: prev_len,
			},
			RunKind::Text {
				buf_offset: next_off,
				..
			},
		) => prev.deleted || prev_off + prev_len == *next_off,
		_ => false,
	}
}

/// Live-safe garbage collection: reclaims 100% of dead UTF-8 bytes from `buf`
/// and coalesces contiguous same-peer tombstones while preserving operation IDs
/// so concurrent remote peers referencing deleted origins still converge identically.
///
/// Returns the number of dead buffer bytes + merged tombstone runs reclaimed.
pub(crate) fn compact_gc(stream: &mut TextStream) -> usize {
	let before_buf = stream.buf.len();
	let before_runs = stream.run_count();
	let (new_buf, runs) = canonical_runs(stream);
	let saved_bytes = before_buf.saturating_sub(new_buf.len());
	let merged_runs = before_runs.saturating_sub(runs.len());

	if saved_bytes > 0 || merged_runs > 0 {
		let marks = std::mem::take(&mut stream.marks);
		stream.rebuild_from_runs(new_buf, runs, marks);
	}

	saved_bytes + merged_runs
}

/// Epoch-level compaction: permanently drops tombstoned runs not pinned by
/// active marks (called by [`CrdtDoc::compact_epoch`](crate::CrdtDoc::compact_epoch)
/// when bumping the compaction epoch).
///
/// Surviving runs whose `origin_left` or `origin_right` pointed to a purged
/// tombstone are re-anchored to their immediate surviving predecessor (or
/// `OpId::ROOT`), allowing dead ephemeral peers to be pruned cleanly.
pub(crate) fn purge_tombstones(stream: &mut TextStream) -> usize {
	let pinned: Vec<OpId> = stream
		.marks
		.iter()
		.flat_map(|mark| [mark.start.op_id, mark.end.op_id])
		.filter(|op| !op.is_root())
		.collect();

	let mut new_buf = String::with_capacity(stream.live_len());
	let mut kept_runs: Vec<Run> = Vec::with_capacity(stream.run_count());
	let mut reclaimed = 0usize;

	for run in stream.iter_runs() {
		if should_keep_during_purge(run, &pinned) {
			kept_runs.push(clone_run_into_buffer(stream, run, &mut new_buf));
		} else {
			reclaimed += 1;
		}
	}

	if reclaimed > 0 {
		let marks = std::mem::take(&mut stream.marks);
		stream.rebuild_from_runs(new_buf, kept_runs, marks);
		reanchor_purged_origins(stream);
	}

	reclaimed
}

fn should_keep_during_purge(run: &Run, pinned: &[OpId]) -> bool {
	!run.deleted
		|| matches!(run.kind, RunKind::SplitMarker { .. })
		|| pinned.iter().any(|&op| run.contains_op(op))
}

fn reanchor_purged_origins(stream: &mut TextStream) {
	let mut fixes: Vec<(u32, usize, OpId, OpId)> = Vec::new();
	let mut prev_end = OpId::ROOT;
	let mut leaf = stream.first_leaf;

	while leaf != NONE_INDEX {
		prev_end = collect_leaf_origin_fixes(stream, leaf, prev_end, &mut fixes);
		leaf = stream.nodes[leaf as usize].as_leaf().next;
	}

	for (leaf_idx, run_idx, new_left, new_right) in fixes {
		let run = &mut stream.nodes[leaf_idx as usize].as_leaf_mut().runs[run_idx];
		run.origin_left = new_left;
		run.origin_right = new_right;
	}
}

fn collect_leaf_origin_fixes(
	stream: &TextStream,
	leaf_idx: u32,
	mut prev_end: OpId,
	fixes: &mut Vec<(u32, usize, OpId, OpId)>,
) -> OpId {
	let leaf_node = stream.nodes[leaf_idx as usize].as_leaf();

	for (index, run) in leaf_node.runs.iter().enumerate() {
		let new_left = resolve_surviving_origin(stream, run.origin_left, prev_end);
		let new_right = resolve_surviving_origin(stream, run.origin_right, OpId::ROOT);

		if new_left != run.origin_left || new_right != run.origin_right {
			fixes.push((leaf_idx, index, new_left, new_right));
		}

		prev_end = run.end_op_id();
	}

	prev_end
}

fn resolve_surviving_origin(stream: &TextStream, origin: OpId, fallback: OpId) -> OpId {
	if origin.is_root() || stream.find_op(origin).is_some() {
		return origin;
	}

	fallback
}

/// Mark every [`PeerIdx`] still referenced by runs or marks in `stream`.
pub(crate) fn collect_referenced_peers(stream: &TextStream, used: &mut [bool]) {
	for run in stream.iter_runs() {
		mark_op_peer(run.op_id, used);
		mark_op_peer(run.origin_left, used);
		mark_op_peer(run.origin_right, used);
	}

	for mark in &stream.marks {
		mark_op_peer(mark.id, used);
		mark_op_peer(mark.start.op_id, used);
		mark_op_peer(mark.end.op_id, used);
	}
}

/// Rewrite every internal [`PeerIdx`] in `stream` through `remap` and rebuild `op_index`.
pub(crate) fn remap_peers(stream: &mut TextStream, remap: &[PeerIdx]) {
	stream.op_index.clear();

	for (node_idx, node) in stream.nodes.iter_mut().enumerate() {
		let BTreeNode::Leaf(leaf) = node else {
			continue;
		};

		for run in &mut leaf.runs {
			run.op_id = remap_op_id(run.op_id, remap);
			run.origin_left = remap_op_id(run.origin_left, remap);
			run.origin_right = remap_op_id(run.origin_right, remap);
			stream.op_index.insert(run.op_id, node_idx as u32);
		}
	}

	for mark in &mut stream.marks {
		mark.id = remap_op_id(mark.id, remap);
		mark.start.op_id = remap_op_id(mark.start.op_id, remap);
		mark.end.op_id = remap_op_id(mark.end.op_id, remap);
	}
}

fn mark_op_peer(op_id: OpId, used: &mut [bool]) {
	if !op_id.is_root()
		&& let Some(slot) = used.get_mut(op_id.peer.as_usize())
	{
		*slot = true;
	}
}

fn remap_op_id(op_id: OpId, remap: &[PeerIdx]) -> OpId {
	if op_id.is_root() {
		return OpId::ROOT;
	}

	OpId::new(remap[op_id.peer.as_usize()], op_id.clock)
}
