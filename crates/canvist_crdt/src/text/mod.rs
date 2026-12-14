//! UTF-8 native B+ tree run-length `FugueMax` text CRDT with first-class
//! `SplitMarker` slices, inline embeds (`U+FFFC`), stable relative anchors,
//! and Peritext rich-text marks (including overlapping same-type marks).

mod btree;
mod fugue;
mod slices;

use crate::peer::NodeId;
use crate::peer::OpId;
use crate::peer::PeerIdx;
use crate::peer::PeerTable;
use crate::value::Value;

/// UTF-8 byte width of an inline embed placeholder (`U+FFFC`, matching `canvist_model::EMBED_CHAR`).
pub const EMBED_UTF8_BYTES: u32 = 3;
/// Unicode Object Replacement Character emitted for inline embeds.
pub const EMBED_CHAR: char = '\u{FFFC}';

/// Bias of a relative [`Anchor`] with respect to its referenced operation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Bias {
	/// Stay immediately to the left of the anchored character.
	Left,
	/// Stay immediately to the right of the anchored character.
	#[default]
	Right,
}

/// Stable character-level position inside a [`TextStream`] used for remote
/// carets, selections, comments, and Peritext mark endpoints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Anchor {
	/// Operation id of the character or stream boundary.
	pub op_id: OpId,
	/// Which side of `op_id` the anchor attaches to.
	pub bias: Bias,
}

impl Anchor {
	/// Anchor at the end of the stream.
	pub const END: Self = Self {
		op_id: OpId::ROOT,
		bias: Bias::Left,
	};
	/// Anchor at the start of the stream.
	pub const START: Self = Self {
		op_id: OpId::ROOT,
		bias: Bias::Right,
	};

	/// Create a new anchor.
	pub const fn new(op_id: OpId, bias: Bias) -> Self {
		Self { op_id, bias }
	}
}

/// Peritext boundary expansion behavior when new text is typed at mark edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Expand {
	/// Expand when typing at the end boundary (e.g. `bold`, `italic`).
	#[default]
	After,
	/// Expand when typing at the start boundary.
	Before,
	/// Expand at both boundaries.
	Both,
	/// Never expand automatically (e.g. `link`, `comment`).
	None,
}

impl Expand {
	/// Encode as a single wire byte.
	pub const fn to_byte(self) -> u8 {
		match self {
			Self::After => 0,
			Self::Before => 1,
			Self::Both => 2,
			Self::None => 3,
		}
	}

	/// Decode from a single wire byte.
	pub const fn from_byte(byte: u8) -> Option<Self> {
		match byte {
			0 => Some(Self::After),
			1 => Some(Self::Before),
			2 => Some(Self::Both),
			3 => Some(Self::None),
			_ => None,
		}
	}
}

/// A Peritext formatting mark or overlapping annotation anchored inside a [`TextStream`].
#[derive(Clone, Debug, PartialEq)]
pub struct MarkSpan {
	/// Globally unique operation id of this mark creation/removal.
	pub id: OpId,
	/// Causal Lamport timestamp ordering mark application across peers.
	pub lamport: u64,
	/// Application-defined mark type id (e.g. bold, italic, link, comment).
	pub kind: u16,
	/// Mark attributes (e.g. link `href`, comment thread id, or `Value::Null`).
	pub attrs: Value,
	/// Inclusive start anchor.
	pub start: Anchor,
	/// Exclusive end anchor.
	pub end: Anchor,
	/// Boundary expansion rule for typing at edges.
	pub expand: Expand,
	/// Whether multiple concurrent marks of the same `kind` may overlap
	/// (true for comments and tracked changes; false for exclusive marks).
	pub allow_overlap: bool,
	/// `true` adds the mark; `false` removes matching marks over `[start, end)`.
	pub active: bool,
}

/// Resolved mark span in UTF-8 byte offsets relative to a block slice.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedMark {
	/// Originating mark operation id.
	pub id: OpId,
	/// Mark type id.
	pub kind: u16,
	/// Mark attributes.
	pub attrs: Value,
	/// Start byte offset within the block slice.
	pub start: usize,
	/// End byte offset within the block slice.
	pub end: usize,
	/// Boundary expansion rule.
	pub expand: Expand,
	/// Whether this mark allows same-kind overlap.
	pub allow_overlap: bool,
}

/// Resolved inline embed item inside a block slice.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedEmbed {
	/// Originating operation id.
	pub op_id: OpId,
	/// UTF-8 byte offset within the block slice (where `U+FFFC` appears).
	pub offset: usize,
	/// Application-defined embed type id.
	pub kind: u16,
	/// Embed attributes.
	pub attrs: Value,
}

/// Payload carried by a single run in a [`TextStream`].
#[derive(Clone, Debug, PartialEq)]
pub enum RunKind {
	/// Contiguous slice into the stream's UTF-8 text buffer (`buf[offset..offset + len]`).
	Text {
		/// Start byte offset inside `TextStream::buf`.
		buf_offset: u32,
		/// Byte length of this UTF-8 slice (also equals its clock span).
		byte_len: u32,
	},
	/// Inline atomic embed occupying `EMBED_UTF8_BYTES` (`U+FFFC`) in document offsets
	/// and `1` logical clock unit.
	Embed {
		/// Application-defined embed type id.
		kind: u16,
		/// Embed attributes.
		attrs: Box<Value>,
	},
	/// First-class Notion-style block split boundary (`0` live UTF-8 bytes, `1` clock unit).
	///
	/// Everything after this live marker belongs to `next_block` until the next
	/// live `SplitMarker`, preserving concurrent edits, deletions, and marks in the tail.
	SplitMarker {
		/// Block node created for the tail after this split.
		next_block: NodeId,
	},
}

/// A single run-length-encoded CRDT item inside a B+ tree leaf.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
	/// Starting operation id of this run.
	pub op_id: OpId,
	/// Left integration origin (or [`OpId::ROOT`]).
	pub origin_left: OpId,
	/// Right integration origin (or [`OpId::ROOT`]).
	pub origin_right: OpId,
	/// Whether this run has been deleted (tombstone).
	pub deleted: bool,
	/// Run payload.
	pub kind: RunKind,
}

impl Run {
	/// Logical clock length consumed by this run (`byte_len` for text, `1` for atoms/markers).
	pub const fn clock_len(&self) -> u32 {
		match self.kind {
			RunKind::Text { byte_len, .. } => byte_len,
			RunKind::Embed { .. } | RunKind::SplitMarker { .. } => 1,
		}
	}

	/// Visible UTF-8 byte length contributed to the live document.
	pub const fn live_bytes(&self) -> u32 {
		if self.deleted {
			return 0;
		}

		match self.kind {
			RunKind::Text { byte_len, .. } => byte_len,
			RunKind::Embed { .. } => EMBED_UTF8_BYTES,
			RunKind::SplitMarker { .. } => 0,
		}
	}

	/// Last operation id contained in this run.
	pub const fn end_op_id(&self) -> OpId {
		self.op_id.advance(self.clock_len().saturating_sub(1))
	}

	/// Whether `target` falls within `[self.op_id, self.op_id + clock_len)`.
	pub const fn contains_op(&self, target: OpId) -> bool {
		target.peer.0 == self.op_id.peer.0
			&& target.clock >= self.op_id.clock
			&& (target.clock as u64) < (self.op_id.clock as u64) + (self.clock_len() as u64)
	}
}

/// Coordinates of a run inside the B+ tree arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RunPos {
	pub(crate) leaf: u32,
	pub(crate) index: usize,
}

/// Output of a local text insertion, ready to emit over the wire.
#[derive(Clone, Debug)]
pub struct LocalInsertOutcome {
	/// Left origin id.
	pub origin_left: OpId,
	/// Right origin id.
	pub origin_right: OpId,
}

/// One removed text or embed run captured for compensating undo.
#[derive(Clone, Debug, PartialEq)]
pub enum RemovedInline {
	/// Removed UTF-8 text snippet.
	Text(String),
	/// Removed inline embed.
	Embed {
		/// Embed kind tag.
		kind: u16,
		/// Embed attributes payload.
		attrs: Box<Value>,
	},
}

/// Output of a local deletion: list of `(OpId, clock_len)` spans tombstoned.
#[derive(Clone, Debug, Default)]
pub struct LocalDeleteOutcome {
	/// Concrete CRDT operation spans tombstoned.
	pub deleted_spans: Vec<(OpId, u32)>,
	/// Deleted text and embed items `(op_id, byte_offset, item)` for compensating undo.
	pub removed_items: Vec<(OpId, usize, RemovedInline)>,
}

/// One shared UTF-8 text stream backing a block (and any sibling blocks split
/// off from it via [`RunKind::SplitMarker`]).
#[derive(Clone, Debug)]
pub struct TextStream {
	/// Owning root block id that originally created this stream.
	pub id: NodeId,
	/// Contiguous append-only UTF-8 text buffer referenced by [`RunKind::Text`].
	pub(crate) buf: String,
	/// Arena of B+ tree internal and leaf nodes.
	pub(crate) nodes: Vec<btree::BTreeNode>,
	/// Index of the root B+ tree node in `nodes`.
	pub(crate) root: u32,
	/// First leaf in document order.
	pub(crate) first_leaf: u32,
	/// Last leaf in document order.
	pub(crate) last_leaf: u32,
	/// Cached leaf touched by the previous edit (`O(1)` sequential fast path).
	pub(crate) cursor_leaf: u32,
	/// Ordered index from each run's starting `OpId` to its current leaf index.
	///
	/// Supports `O(log runs)` lookup of any `OpId` across 1,000,000+ peers with
	/// zero per-peer `Vec` allocations and zero `O(N)` middle shifts on split.
	pub(crate) op_index: crate::collections::OpIndex,
	/// Peritext marks anchored in this stream.
	pub(crate) marks: Vec<MarkSpan>,
}

impl TextStream {
	/// Create an empty text stream owned by `id`.
	pub fn new(id: NodeId) -> Self {
		let leaf = btree::BTreeNode::new_leaf();

		Self {
			id,
			buf: String::new(),
			nodes: vec![leaf],
			root: 0,
			first_leaf: 0,
			last_leaf: 0,
			cursor_leaf: 0,
			op_index: crate::collections::OpIndex::new(),
			marks: Vec::new(),
		}
	}

	/// Total live UTF-8 bytes across the entire stream (including all split slices).
	pub fn live_len(&self) -> usize {
		self.nodes[self.root as usize].live_bytes() as usize
	}

	/// Total logical units (live + tombstones + markers) across the entire stream.
	pub fn total_units(&self) -> u32 {
		self.nodes[self.root as usize].total_units()
	}

	/// Number of distinct CRDT runs stored in the B+ tree.
	pub fn run_count(&self) -> usize {
		self.op_index.len()
	}

	/// Number of Peritext mark spans attached to this stream.
	pub fn mark_count(&self) -> usize {
		self.marks.len()
	}

	/// Immutable view of all Peritext marks in this stream.
	pub fn marks(&self) -> &[MarkSpan] {
		&self.marks
	}

	/// Append UTF-8 bytes into the internal string buffer and return `(offset, len)`.
	pub(crate) fn push_text_bytes(&mut self, text: &str) -> (u32, u32) {
		let offset = self.buf.len() as u32;
		self.buf.push_str(text);

		(offset, text.len() as u32)
	}

	/// Resolve a [`RunKind::Text`] slice into `&str`.
	pub fn run_str<'a>(&'a self, run: &Run) -> &'a str {
		match run.kind {
			RunKind::Text {
				buf_offset,
				byte_len,
			} => {
				let start = buf_offset as usize;
				let end = start + byte_len as usize;
				&self.buf[start..end]
			}
			RunKind::Embed { .. } | RunKind::SplitMarker { .. } => "",
		}
	}

	/// Iterate over every run in document order across all leaves.
	pub fn iter_runs(&self) -> impl Iterator<Item = &Run> + '_ {
		RunIter {
			stream: self,
			leaf: self.first_leaf,
			index: 0,
		}
	}

	/// Materialize the full live text of this stream (across all split slices).
	pub fn full_text(&self) -> String {
		let mut output = String::with_capacity(self.live_len());

		for run in self.iter_runs() {
			if run.deleted {
				continue;
			}

			match run.kind {
				RunKind::Text { .. } => output.push_str(self.run_str(run)),
				RunKind::Embed { .. } => output.push(EMBED_CHAR),
				RunKind::SplitMarker { .. } => {}
			}
		}

		output
	}

	/// Construct a decoded stream directly from canonical ordered runs without
	/// allocating a throwaway leaf vector on the common single-leaf path.
	pub(crate) fn from_decoded(
		id: NodeId,
		buf: String,
		runs: Vec<Run>,
		marks: Vec<MarkSpan>,
	) -> Self {
		let mut stream = Self {
			id,
			buf,
			nodes: Vec::with_capacity(1),
			root: 0,
			first_leaf: 0,
			last_leaf: 0,
			cursor_leaf: 0,
			op_index: crate::collections::OpIndex::new(),
			marks,
		};
		stream.populate_from_runs(runs);

		stream
	}

	/// Rebuild this stream cleanly from a canonical ordered run list (used by
	/// deterministic snapshot decoding and GC compaction).
	pub(crate) fn rebuild_from_runs(&mut self, buf: String, runs: Vec<Run>, marks: Vec<MarkSpan>) {
		self.buf = buf;
		self.nodes.clear();
		self.root = 0;
		self.first_leaf = 0;
		self.last_leaf = 0;
		self.cursor_leaf = 0;
		self.op_index.clear();
		self.marks = marks;
		self.populate_from_runs(runs);
	}

	fn populate_from_runs(&mut self, runs: Vec<Run>) {
		if runs.len() <= btree::LEAF_MAX {
			let mut metrics = btree::Metrics::default();

			for run in &runs {
				metrics = metrics.add(btree::Metrics::from_run(run));
				self.op_index.insert(run.op_id, 0);
			}

			self.nodes.push(btree::BTreeNode::Leaf(btree::LeafNode {
				runs,
				metrics,
				prev: crate::peer::NONE_INDEX,
				next: crate::peer::NONE_INDEX,
				parent: crate::peer::NONE_INDEX,
			}));

			return;
		}

		self.nodes.push(btree::BTreeNode::new_leaf());

		for run in runs {
			self.append_run_bulk(run);
		}
	}

	/// Whether `target` (or [`OpId::ROOT`]) is currently present in this stream.
	pub fn contains_op(&self, target: OpId) -> bool {
		target.is_root() || self.find_op(target).is_some()
	}

	/// Whether this stream currently contains any live [`RunKind::SplitMarker`].
	pub fn has_split_markers(&self) -> bool {
		self.nodes[self.root as usize].split_markers() > 0
	}

	/// Check whether a peer id is unused here (placeholder helper for re-exports).
	pub fn is_empty(&self) -> bool {
		self.live_len() == 0
	}

	/// Convenience wrapper delegating to `FugueMax` integration.
	pub fn integrate_run(&mut self, run: Run, peers: &PeerTable) -> bool {
		fugue::integrate_run(self, run, peers)
	}

	/// Integrate a remote run and optionally return its live UTF-8 byte offset.
	pub(crate) fn integrate_run_at_offset(
		&mut self,
		run: Run,
		peers: &PeerTable,
		compute_offset: bool,
	) -> Option<usize> {
		fugue::integrate_run_at_offset(self, run, peers, compute_offset)
	}

	/// Apply a remote or local deletion of `clock_len` units starting at `start_id`.
	pub fn delete_range_by_id(&mut self, start_id: OpId, clock_len: u32) -> bool {
		fugue::delete_range_by_id(self, start_id, clock_len)
	}

	/// Perform a local UTF-8 text insert at stream-wide live byte offset `byte_offset`.
	pub fn local_insert_text(
		&mut self,
		byte_offset: usize,
		op_id: OpId,
		text: &str,
	) -> LocalInsertOutcome {
		fugue::local_insert_text(self, byte_offset, op_id, text)
	}

	/// Perform a local inline embed insert at stream-wide live byte offset `byte_offset`.
	pub fn local_insert_embed(
		&mut self,
		byte_offset: usize,
		op_id: OpId,
		kind: u16,
		attrs: Value,
	) -> LocalInsertOutcome {
		fugue::local_insert_embed(self, byte_offset, op_id, kind, attrs)
	}

	/// Perform a local `SplitMarker` insert at stream-wide live byte offset `byte_offset`.
	pub fn local_insert_split(
		&mut self,
		byte_offset: usize,
		op_id: OpId,
		next_block: NodeId,
	) -> LocalInsertOutcome {
		fugue::local_insert_split(self, byte_offset, op_id, next_block)
	}

	/// Perform a local UTF-8 text insertion inside `slice_start`'s slice.
	pub fn local_insert_text_in_slice(
		&mut self,
		slice_start: Option<OpId>,
		local_offset: usize,
		op_id: OpId,
		text: &str,
	) -> LocalInsertOutcome {
		fugue::local_insert_text_in_slice(self, slice_start, local_offset, op_id, text)
	}

	/// Perform a local inline embed insertion inside `slice_start`'s slice.
	pub fn local_insert_embed_in_slice(
		&mut self,
		slice_start: Option<OpId>,
		local_offset: usize,
		op_id: OpId,
		kind: u16,
		attrs: Value,
	) -> LocalInsertOutcome {
		fugue::local_insert_embed_in_slice(self, slice_start, local_offset, op_id, kind, attrs)
	}

	/// Perform a local split marker insertion inside `slice_start`'s slice.
	pub fn local_insert_split_in_slice(
		&mut self,
		slice_start: Option<OpId>,
		local_offset: usize,
		op_id: OpId,
		next_block: NodeId,
	) -> LocalInsertOutcome {
		fugue::local_insert_split_in_slice(self, slice_start, local_offset, op_id, next_block)
	}

	/// Perform a local UTF-8 deletion of `byte_len` live bytes at `byte_offset`.
	pub fn local_delete_bytes(
		&mut self,
		byte_offset: usize,
		byte_len: usize,
	) -> LocalDeleteOutcome {
		fugue::local_delete_bytes(self, byte_offset, byte_len)
	}

	/// Perform a local UTF-8 deletion inside `slice_start`'s slice without crossing
	/// a `SplitMarker`.
	pub fn local_delete_bytes_in_slice(
		&mut self,
		slice_start: Option<OpId>,
		local_offset: usize,
		byte_len: usize,
	) -> LocalDeleteOutcome {
		fugue::local_delete_bytes_in_slice(self, slice_start, local_offset, byte_len)
	}

	/// Resolve a stream-wide live UTF-8 byte offset to a stable [`Anchor`].
	pub fn anchor_at_offset(&self, byte_offset: usize, bias: Bias) -> Anchor {
		slices::anchor_at_offset(self, byte_offset, bias)
	}

	/// Resolve a slice-relative live UTF-8 byte offset to a stable [`Anchor`]
	/// bounded by the slice's `SplitMarker` boundaries.
	pub fn anchor_at_slice_offset(
		&self,
		slice_start: Option<OpId>,
		local_offset: usize,
		bias: Bias,
	) -> Anchor {
		slices::anchor_at_slice_offset(self, slice_start, local_offset, bias)
	}

	/// Resolve a stable [`Anchor`] back to a stream-wide live UTF-8 byte offset.
	pub fn offset_of_anchor(&self, anchor: Anchor) -> usize {
		slices::offset_of_anchor(self, anchor)
	}

	/// Compute the stream-wide live UTF-8 byte range `[start, end)` belonging to
	/// the slice starting at `slice_start` (or `None` for the head block).
	pub fn slice_byte_range(&self, slice_start: Option<OpId>) -> (usize, usize) {
		slices::slice_byte_range(self, slice_start)
	}

	/// Return the [`OpId`] of the first live `SplitMarker` terminating the slice
	/// starting at `slice_start`, if any.
	pub fn next_split_marker(&self, slice_start: Option<OpId>) -> Option<OpId> {
		slices::next_split_marker(self, slice_start)
	}

	/// Zero-copy view of the live UTF-8 text when the stream holds a single
	/// live contiguous text run with no embeds or split markers (the common
	/// case for freshly decoded snapshots).
	pub fn as_contiguous_str(&self) -> Option<&str> {
		if self.has_split_markers() || self.run_count() != 1 {
			return None;
		}

		let leaf = self.nodes.get(self.first_leaf as usize)?.as_leaf();
		let run = leaf.runs.first()?;

		if run.deleted {
			return None;
		}

		match run.kind {
			RunKind::Text {
				buf_offset,
				byte_len,
			} => {
				let start = buf_offset as usize;
				self.buf.get(start..start + byte_len as usize)
			}
			RunKind::Embed { .. } | RunKind::SplitMarker { .. } => None,
		}
	}

	/// Materialize the live UTF-8 text of the block slice starting at `slice_start`.
	pub fn slice_text(&self, slice_start: Option<OpId>) -> String {
		slices::slice_text(self, slice_start)
	}

	/// Resolve all active embeds inside the block slice starting at `slice_start`.
	pub fn slice_embeds(&self, slice_start: Option<OpId>) -> Vec<ResolvedEmbed> {
		slices::slice_embeds(self, slice_start)
	}

	/// Add or remove a Peritext mark span (idempotent by `mark.id`).
	pub fn apply_mark(&mut self, mark: MarkSpan, peers: &PeerTable) -> bool {
		slices::apply_mark(self, mark, peers)
	}

	/// Resolve all active Peritext marks overlapping the block slice starting at `slice_start`.
	pub fn slice_marks(&self, slice_start: Option<OpId>, peers: &PeerTable) -> Vec<ResolvedMark> {
		slices::slice_marks(self, slice_start, peers)
	}

	/// Live-safe GC: compact dead UTF-8 buffer bytes and coalesce adjacent tombstones
	/// without breaking concurrent peers referencing deleted origins.
	pub fn compact_gc(&mut self) -> usize {
		slices::compact_gc(self)
	}

	/// Epoch compaction: permanently drop unpinned tombstone runs.
	pub fn purge_tombstones(&mut self) -> usize {
		slices::purge_tombstones(self)
	}

	/// Compute a deterministic, canonical run list merging contiguous same-peer runs
	/// for byte-identical snapshot encoding.
	pub fn canonical_runs(&self) -> (String, Vec<Run>) {
		slices::canonical_runs(self)
	}

	/// Populate caller-owned `out_buf` and `runs` buffers with canonical
	/// coalesced runs (reused across streams during snapshot encoding).
	pub(crate) fn canonical_runs_into(&self, out_buf: &mut String, runs: &mut Vec<Run>) {
		slices::canonical_runs_into(self, out_buf, runs);
	}

	/// Fast path for snapshot encoding: if this stream holds exactly one live
	/// text run covering its entire buffer, return `(&str, &Run)` without
	/// copying text or cloning runs.
	pub(crate) fn single_live_text_run(&self) -> Option<(&str, &Run)> {
		if self.nodes.len() != 1 {
			return None;
		}

		let leaf = self.nodes[0].as_leaf();

		if leaf.runs.len() != 1 {
			return None;
		}

		let run = &leaf.runs[0];

		if run.deleted {
			return None;
		}

		let RunKind::Text {
			buf_offset,
			byte_len,
		} = run.kind
		else {
			return None;
		};

		let start = buf_offset as usize;
		let end = start + byte_len as usize;

		self.buf.get(start..end).map(|text| (text, run))
	}

	/// Mark every [`PeerIdx`] still referenced by runs or marks in this stream.
	pub(crate) fn collect_referenced_peers(&self, used: &mut [bool]) {
		slices::collect_referenced_peers(self, used);
	}

	/// Rewrite every internal [`PeerIdx`] in this stream through `remap`.
	pub(crate) fn remap_peers(&mut self, remap: &[PeerIdx]) {
		slices::remap_peers(self, remap);
	}
}

struct RunIter<'a> {
	stream: &'a TextStream,
	leaf: u32,
	index: usize,
}

impl<'a> Iterator for RunIter<'a> {
	type Item = &'a Run;

	fn next(&mut self) -> Option<Self::Item> {
		loop {
			if self.leaf == crate::peer::NONE_INDEX {
				return None;
			}

			let leaf_node = self.stream.nodes[self.leaf as usize].as_leaf();

			if self.index < leaf_node.runs.len() {
				let item = &leaf_node.runs[self.index];
				self.index += 1;
				return Some(item);
			}

			self.leaf = leaf_node.next;
			self.index = 0;
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::peer::PeerId;
	use crate::peer::REMOTE_CLOCK_CEILING;

	fn integrate_text_run(
		stream_owner: u64,
		peer: PeerIdx,
		peers: &PeerTable,
		clock: u32,
		text: &str,
	) -> (TextStream, Run) {
		let mut stream = TextStream::new(NodeId::new(PeerId::new(stream_owner).expect("peer"), 0));
		let (buf_offset, byte_len) = stream.push_text_bytes(text);
		let run = Run {
			op_id: OpId::new(peer, clock),
			origin_left: OpId::ROOT,
			origin_right: OpId::ROOT,
			deleted: false,
			kind: RunKind::Text {
				buf_offset,
				byte_len,
			},
		};
		assert!(stream.integrate_run(run.clone(), peers));

		(stream, run)
	}

	#[test]
	fn find_op_and_contains_op_handle_top_of_u32_range() {
		let mut peers = PeerTable::new();
		let peer = peers.intern(PeerId::new(1).expect("peer"));

		let (near_max_stream, near_max_run) =
			integrate_text_run(1, peer, &peers, u32::MAX - 1, "ab");
		assert!(near_max_run.contains_op(OpId::new(peer, u32::MAX - 1)));
		assert!(near_max_run.contains_op(OpId::new(peer, u32::MAX)));
		assert_eq!(
			near_max_stream
				.find_op(OpId::new(peer, u32::MAX - 1))
				.map(|(_, offset)| offset),
			Some(0)
		);
		assert_eq!(
			near_max_stream
				.find_op(OpId::new(peer, u32::MAX))
				.map(|(_, offset)| offset),
			Some(1)
		);

		let (max_stream, max_run) = integrate_text_run(2, peer, &peers, u32::MAX, "z");
		assert!(max_run.contains_op(OpId::new(peer, u32::MAX)));
		assert_eq!(
			max_stream
				.find_op(OpId::new(peer, u32::MAX))
				.map(|(_, offset)| offset),
			Some(0)
		);

		let top_clock = REMOTE_CLOCK_CEILING - 1;
		let (top_stream, top_run) = integrate_text_run(3, peer, &peers, top_clock, "t");
		assert!(top_run.contains_op(OpId::new(peer, top_clock)));
		assert_eq!(
			top_stream
				.find_op(OpId::new(peer, top_clock))
				.map(|(_, offset)| offset),
			Some(0)
		);
	}
}
