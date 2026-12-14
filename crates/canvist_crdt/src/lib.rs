#![doc(
	html_logo_url = "https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/web/icon.svg",
	html_favicon_url = "https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/web/favicon.svg"
)]
#![forbid(unsafe_code)]
//! # `canvist_crdt`
//!
//! Purpose-built CRDT engine powering real-time collaboration for both `canvist`
//! documents and canvas scenes.
//!
//! ## Core Design
//!
//! - **Unified [`MovableTree`]:** Kleppmann's commutative undo-do-redo movable tree
//!   with integer-prefix base-256 [`FracKey`] ordering (`O(log siblings)` inserts
//!   and zero-copy subtree moves that preserve concurrent edits inside moved blocks).
//! - **UTF-8 Native B+ Tree `FugueMax` [`TextStream`]:** Direct UTF-8 byte indexing
//!   (no UTF-16 scans), maximal non-interleaving concurrency, `O(1)` sequential
//!   typing coalescing, and first-class inline embeds (`U+FFFC`).
//! - **Lossless Concurrent Block Split & Join:** Notion-style `SplitMarker` items
//!   keep concurrent edits, deletions, and marks in the tail attached to the new block.
//! - **Native Peritext Rich-Text Marks:** Explicit expandability ([`Expand`]) and
//!   overlapping same-type marks (for comments and tracked changes).
//! - **Unboxed Typed [`Value`] & GC-Safe [`UndoHistory`]:** Zero JSON allocation
//!   on 60–120fps canvas drags, drag-coalescing undo, and safe live-only GC.
//! - **Deterministic Columnar Snapshots & [`LazySnapshot`]:** Byte-identical
//!   snapshots, sub-millisecond lazy opens with on-demand stream hydration,
//!   shallow epoch compaction, and [`DecodeLimits`] `DoS` protection.
//!
//! # Example
//!
//! ```
//! use canvist_crdt::{CrdtDoc, NodeId, PeerId, Track};
//!
//! let mut alice = CrdtDoc::new(PeerId::new(1)?);
//! let para = alice.insert_node(NodeId::ROOT, 0, 1, Some("abcdef"), Track::Step);
//! let snap = alice.encode_snapshot();
//!
//! let mut bob = CrdtDoc::decode_snapshot(PeerId::new(2)?, &snap)?;
//!
//! // Alice splits at offset 3 while Bob edits the tail concurrently!
//! let tail = alice.split_block(para, 3, 1, Track::Step).expect("split");
//! bob.insert_text(para, 5, "!", Track::Step);
//!
//! let from_alice = alice.take_delta();
//! let from_bob = bob.take_delta();
//! bob.apply_update(&from_alice)?;
//! alice.apply_update(&from_bob)?;
//!
//! // Both peers converge losslessly: Bob's "!" stayed inside the split tail!
//! assert_eq!(alice.block_text(para).as_deref(), Some("abc"));
//! assert_eq!(alice.block_text(tail).as_deref(), Some("de!f"));
//! assert_eq!(bob.block_text(para), alice.block_text(para));
//! assert_eq!(bob.block_text(tail), alice.block_text(tail));
//! # Ok::<(), canvist_crdt::CrdtError>(())
//! ```

mod apply;
pub mod codec;
mod collections;
pub mod error;
pub mod frac;
pub mod op;
pub mod peer;
pub mod protocol;
pub mod sort;
pub mod text;
pub mod tree;
pub mod undo;
pub mod value;

pub use codec::DecodeLimits;
pub use codec::decode_version_vector;
pub use codec::encode_version_vector;
pub use codec::snapshot::LazySnapshot;
pub use error::CrdtError;
pub use error::Result;
pub use frac::FracKey;
pub use op::Op;
pub use op::PendingQueue;
pub use op::WireAnchor;
pub use peer::DenseVersionVector;
pub use peer::LamportStamp;
pub use peer::NodeId;
pub use peer::OpId;
pub use peer::PeerId;
pub use peer::PeerIdx;
pub use peer::PeerTable;
pub use peer::REMOTE_CLOCK_CEILING;
pub use peer::VersionVector;
pub use peer::WireOpId;
pub use protocol::Awareness;
pub use protocol::AwarenessDelta;
pub use protocol::Envelope;
pub use protocol::PeerPresence;
pub use protocol::SyncMessage;
use rustc_hash::FxHashMap;
pub use text::Anchor;
pub use text::Bias;
pub use text::EMBED_CHAR;
pub use text::EMBED_UTF8_BYTES;
pub use text::Expand;
pub use text::MarkSpan;
pub use text::ResolvedEmbed;
pub use text::ResolvedMark;
pub use text::TextStream;
pub use tree::LwwRegister;
pub use tree::MovableTree;
pub use tree::PropKey;
pub use tree::TreeNode;
pub use undo::Track;
pub use undo::UndoAction;
pub use undo::UndoHistory;
pub use value::Value;

/// Maximum recent ops retained in the fast-diff ring buffer before `encode_diff`
/// falls back to a deterministic columnar snapshot.
const RECENT_OP_LOG_CAP: usize = 8_192;

/// Summary of what changed when applying an incoming binary update.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApplySummary {
	/// Number of operations integrated immediately.
	pub applied_ops: usize,
	/// Number of operations still queued waiting for causal dependencies.
	pub pending_ops: usize,
	/// Whether any visible document or scene state changed.
	pub changed: bool,
}

/// Exact incremental plain-text insertion recorded on an unsplit, unmarked
/// [`TextStream`], allowing mirrors to splice in `O(log runs)` without diffing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextInsertEvent {
	/// Target text stream id.
	pub stream: NodeId,
	/// Live UTF-8 byte offset where `text` was inserted.
	pub offset: usize,
	/// UTF-8 bytes inserted.
	pub text: String,
}

/// Incremental log of remote or undo/redo mutations applied to a [`CrdtDoc`].
///
/// Opt in with [`CrdtDoc::set_track_changes`] and drain after
/// [`CrdtDoc::apply_update`], [`CrdtDoc::undo`], or [`CrdtDoc::redo`] via
/// [`CrdtDoc::take_changes`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangeSet {
	/// Nodes created, moved, deleted/restored, or retyped.
	pub nodes: Vec<NodeId>,
	/// Specific `(node_id, prop_key)` pairs whose LWW value changed.
	pub props: Vec<(NodeId, PropKey)>,
	/// Text streams requiring full slice reconciliation (deletes, marks, embeds, splits).
	pub streams: Vec<NodeId>,
	/// Fast-path plain-text insertions at exact UTF-8 byte offsets.
	pub text_inserts: Vec<TextInsertEvent>,
	/// Set when a full columnar snapshot (`CVSN`) was merged.
	pub full_sync: bool,
}

impl ChangeSet {
	/// Whether no remote or undo/redo changes have been recorded.
	pub fn is_empty(&self) -> bool {
		!self.full_sync
			&& self.nodes.is_empty()
			&& self.props.is_empty()
			&& self.streams.is_empty()
			&& self.text_inserts.is_empty()
	}
}

/// Unified collaborative CRDT document backing both `canvist` rich-text documents
/// and `canvist` canvas scenes.
#[derive(Clone, Debug)]
pub struct CrdtDoc {
	local_peer: PeerId,
	local_idx: PeerIdx,
	next_node_seq: u32,
	next_clock: u32,
	pub(crate) epoch: u64,
	pub(crate) lamport: u64,
	pub(crate) peers: PeerTable,
	pub(crate) frontier: DenseVersionVector,
	pub(crate) tree: MovableTree,
	pub(crate) streams: FxHashMap<NodeId, TextStream>,
	pending: PendingQueue,
	outbox: Vec<Op>,
	recent_log: Vec<Op>,
	recent_log_truncated: bool,
	undo: UndoHistory,
	limits: DecodeLimits,
	pub(crate) track_changes: bool,
	pub(crate) changes: ChangeSet,
}

impl CrdtDoc {
	/// Create a new empty CRDT document owned by `local_peer`.
	pub fn new(local_peer: PeerId) -> Self {
		let mut peers = PeerTable::new();
		let local_idx = peers.intern(local_peer);

		Self {
			local_peer,
			local_idx,
			next_node_seq: 0,
			next_clock: 1,
			epoch: 0,
			lamport: 0,
			peers,
			frontier: DenseVersionVector::new(),
			tree: MovableTree::new(),
			streams: FxHashMap::default(),
			pending: PendingQueue::default(),
			outbox: Vec::new(),
			recent_log: Vec::new(),
			recent_log_truncated: false,
			undo: UndoHistory::default(),
			limits: DecodeLimits::default(),
			track_changes: false,
			changes: ChangeSet::default(),
		}
	}

	/// Reconstruct a [`CrdtDoc`] from decoded snapshot components.
	pub(crate) fn from_decoded(
		local_peer: PeerId,
		epoch: u64,
		lamport: u64,
		mut peers: PeerTable,
		frontier: DenseVersionVector,
		tree: MovableTree,
		streams: FxHashMap<NodeId, TextStream>,
	) -> Self {
		let local_idx = peers.intern(local_peer);
		let next_clock = frontier.clock(local_idx).saturating_add(1);
		let next_node_seq = tree
			.nodes
			.keys()
			.filter(|node_id| node_id.peer == local_peer)
			.map(|node_id| node_id.seq.saturating_add(1))
			.max()
			.unwrap_or(0);

		Self {
			local_peer,
			local_idx,
			next_node_seq,
			next_clock,
			epoch,
			lamport,
			peers,
			frontier,
			tree,
			streams,
			pending: PendingQueue::default(),
			outbox: Vec::new(),
			recent_log: Vec::new(),
			recent_log_truncated: true,
			undo: UndoHistory::default(),
			limits: DecodeLimits::default(),
			track_changes: false,
			changes: ChangeSet::default(),
		}
	}

	/// Enable or disable incremental [`ChangeSet`] recording on remote updates
	/// and undo/redo operations.
	pub fn set_track_changes(&mut self, enabled: bool) {
		self.track_changes = enabled;

		if !enabled {
			self.changes = ChangeSet::default();
		}
	}

	/// Drain all recorded remote and undo/redo changes since the previous call.
	pub fn take_changes(&mut self) -> ChangeSet {
		std::mem::take(&mut self.changes)
	}

	/// Whether any recorded changes are waiting to be drained.
	pub fn has_changes(&self) -> bool {
		!self.changes.is_empty()
	}

	/// Configure decode limits used by [`CrdtDoc::apply_update`].
	pub fn set_decode_limits(&mut self, limits: DecodeLimits) {
		self.limits = limits;
	}

	/// Current decode limits.
	pub const fn decode_limits(&self) -> DecodeLimits {
		self.limits
	}

	/// Local collaborator's peer identifier.
	pub const fn local_peer(&self) -> PeerId {
		self.local_peer
	}

	/// Current compaction epoch.
	pub const fn epoch(&self) -> u64 {
		self.epoch
	}

	/// Number of distinct peers registered in this document's peer table.
	pub fn peer_count(&self) -> usize {
		self.peers.len()
	}

	/// Immutable access to the underlying [`MovableTree`].
	pub const fn tree(&self) -> &MovableTree {
		&self.tree
	}

	/// Immutable access to the peer interning table.
	pub const fn peers(&self) -> &PeerTable {
		&self.peers
	}

	/// Immutable access to a text stream by its owning stream id.
	pub fn stream(&self, stream_id: NodeId) -> Option<&TextStream> {
		self.streams.get(&stream_id)
	}

	/// Number of out-of-order operations currently buffered waiting for dependencies.
	pub fn pending_count(&self) -> usize {
		self.pending.len()
	}

	/// Drop every operation still waiting for a causal dependency without
	/// integrating it, and return how many were dropped.
	///
	/// The document's content, version vector and undo history are untouched:
	/// only operations that were never integrated are dropped. Clients resend
	/// what was dropped on their next sync exchange.
	pub fn discard_pending(&mut self) -> usize {
		std::mem::take(&mut self.pending).len()
	}

	/// Export this document's wire-portable [`VersionVector`].
	pub fn version_vector(&self) -> VersionVector {
		self.frontier.to_wire(&self.peers, self.epoch)
	}

	/// Encode this document's [`VersionVector`] to bytes for `SyncStep1`.
	pub fn encode_version_vector(&self) -> Vec<u8> {
		encode_version_vector(&self.version_vector())
	}

	/// Whether at least one local undo step is available.
	pub fn can_undo(&self) -> bool {
		self.undo.can_undo()
	}

	/// Whether at least one local redo step is available.
	pub fn can_redo(&self) -> bool {
		self.undo.can_redo()
	}

	/// Clear local undo and redo stacks.
	pub fn clear_undo(&mut self) {
		self.undo.clear();
	}

	// -------------------------------------------------------------------------
	// Tree mutations (Documents & Canvas Scenes)
	// -------------------------------------------------------------------------

	/// Insert a new block or scene node under `parent` at child position `index`.
	pub fn insert_node(
		&mut self,
		parent: NodeId,
		index: usize,
		kind: u16,
		initial_text: Option<&str>,
		track: Track,
	) -> NodeId {
		let jitter = self.next_jitter();
		let key = self.tree.key_at_index(parent, index, jitter);

		self.insert_node_with_key(parent, key, kind, initial_text, track)
	}

	/// Insert a new block or scene node under `parent` with an explicit [`FracKey`].
	pub fn insert_node_with_key(
		&mut self,
		parent: NodeId,
		key: FracKey,
		kind: u16,
		initial_text: Option<&str>,
		track: Track,
	) -> NodeId {
		let node_id = self.alloc_node_id();
		self.insert_node_with_id(node_id, parent, key, kind, initial_text, track);

		node_id
	}

	/// Insert a block or scene node with a caller-supplied [`NodeId`] (useful when
	/// mirroring `canvist_model::BlockId` or `canvist_scene::NodeId` 1:1).
	pub fn insert_node_with_id(
		&mut self,
		node_id: NodeId,
		parent: NodeId,
		key: FracKey,
		kind: u16,
		initial_text: Option<&str>,
		track: Track,
	) {
		self.observe_node_seq(node_id);
		let stamp = self.tick_lamport();

		let initial_text_payload = initial_text.map(|text| {
			let units = text.len().max(1) as u32;
			let op_id = self.alloc_clock(units);
			let mut stream = TextStream::new(node_id);

			if !text.is_empty() {
				stream.local_insert_text(0, op_id, text);
			}

			self.streams.insert(node_id, stream);

			(self.peers.to_wire(op_id), text.to_owned())
		});

		let stream_ref = initial_text.map(|_| node_id);
		self.tree
			.insert_node(node_id, kind, parent, key.clone(), stamp, stream_ref, None);

		let operation = Op::InsertNode {
			node_id,
			kind,
			parent,
			key,
			stamp,
			initial_text: initial_text_payload,
			slice_binding: None,
		};
		self.emit_op(operation);
		self.undo.record(UndoAction::CreatedNode { node_id }, track);
	}

	/// Move `node_id` under `new_parent` at child index `new_index` (zero-copy!).
	pub fn move_node(
		&mut self,
		node_id: NodeId,
		new_parent: NodeId,
		new_index: usize,
		track: Track,
	) -> bool {
		let jitter = self.next_jitter();
		let key = self.tree.key_at_index(new_parent, new_index, jitter);

		self.move_node_with_key(node_id, new_parent, key, track)
	}

	/// Move `node_id` immediately after `sibling_id` under `new_parent` in `O(log siblings)`.
	pub fn move_node_after(
		&mut self,
		node_id: NodeId,
		new_parent: NodeId,
		sibling_id: NodeId,
		track: Track,
	) -> bool {
		let jitter = self.next_jitter();
		let key = self.tree.key_after(new_parent, sibling_id, jitter);

		self.move_node_with_key(node_id, new_parent, key, track)
	}

	/// Move `node_id` to `(new_parent, new_key)` (zero-copy, cycle-safe).
	pub fn move_node_with_key(
		&mut self,
		node_id: NodeId,
		new_parent: NodeId,
		new_key: FracKey,
		track: Track,
	) -> bool {
		let Some((old_parent, old_key)) = self
			.tree
			.get(node_id)
			.map(|node| (node.parent, node.key.clone()))
		else {
			return false;
		};

		let stamp = self.tick_lamport();

		if !self
			.tree
			.apply_move(node_id, new_parent, new_key.clone(), stamp)
		{
			return false;
		}

		self.emit_op(Op::MoveNode {
			node_id,
			parent: new_parent,
			key: new_key.clone(),
			stamp,
		});
		self.undo.record(
			UndoAction::MovedNode {
				node_id,
				old_parent,
				old_key,
				new_parent,
				new_key,
			},
			track,
		);

		true
	}

	/// Delete or restore `node_id`.
	pub fn set_deleted(&mut self, node_id: NodeId, deleted: bool, track: Track) -> bool {
		let Some(old_deleted) = self.tree.get(node_id).map(|node| node.deleted.value) else {
			return false;
		};

		let stamp = self.tick_lamport();

		if !self.tree.set_deleted(node_id, deleted, stamp) {
			return false;
		}

		self.emit_op(Op::SetDeleted {
			node_id,
			deleted,
			stamp,
		});
		self.undo.record(
			UndoAction::ChangedDeleted {
				node_id,
				old_deleted,
				new_deleted: deleted,
			},
			track,
		);

		true
	}

	/// Change `node_id`'s block or scene node type.
	pub fn set_kind(&mut self, node_id: NodeId, kind: u16, track: Track) -> bool {
		let Some(old_kind) = self.tree.get(node_id).map(|node| node.kind.value) else {
			return false;
		};

		let stamp = self.tick_lamport();

		if !self.tree.set_kind(node_id, kind, stamp) {
			return false;
		}

		self.emit_op(Op::SetKind {
			node_id,
			kind,
			stamp,
		});
		self.undo.record(
			UndoAction::ChangedKind {
				node_id,
				old_kind,
				new_kind: kind,
			},
			track,
		);

		true
	}

	/// Set or clear (`Value::Null`) a property or block attribute on `node_id`.
	pub fn set_prop(&mut self, node_id: NodeId, key: PropKey, value: Value, track: Track) -> bool {
		if self.tree.get(node_id).is_none() {
			return false;
		}

		let coalesce_undo = track == Track::Merge && self.undo.can_coalesce_prop(node_id, &key);
		let old_value = if track == Track::Untracked || coalesce_undo {
			None
		} else {
			Some(
				self.tree
					.get(node_id)
					.and_then(|node| node.prop(&key))
					.cloned()
					.unwrap_or(Value::Null),
			)
		};

		let stamp = self.tick_lamport();

		if !self.tree.set_prop_ref(node_id, &key, &value, stamp) {
			return false;
		}

		if coalesce_undo {
			self.undo.update_coalesced_prop(&value);
		} else if let Some(old_value) = old_value {
			self.undo.record(
				UndoAction::ChangedProp {
					node_id,
					key: key.clone(),
					old_value,
					new_value: value.clone(),
				},
				track,
			);
		}

		self.emit_op(Op::SetProp {
			node_id,
			key,
			value,
			stamp,
		});

		true
	}

	/// Read a property or attribute on `node_id`.
	pub fn prop(&self, node_id: NodeId, key: &PropKey) -> Option<&Value> {
		self.tree.get(node_id)?.prop(key)
	}

	// -------------------------------------------------------------------------
	// Text, Embeds, Lossless Split/Join, Anchors, and Peritext Marks
	// -------------------------------------------------------------------------

	/// Insert UTF-8 `text` into `block_id` at block-relative UTF-8 byte `offset`.
	pub fn insert_text(
		&mut self,
		block_id: NodeId,
		offset: usize,
		text: &str,
		track: Track,
	) -> bool {
		if text.is_empty() {
			return false;
		}

		let Some((stream_id, marker)) = self.block_stream_binding(block_id) else {
			return false;
		};

		let op_id = self.alloc_clock(text.len() as u32);
		let (outcome, base_offset) = {
			let Some(stream) = self.streams.get_mut(&stream_id) else {
				return false;
			};
			let (slice_lo, slice_hi) = stream.slice_byte_range(marker);
			let clamped_local = offset.min(slice_hi - slice_lo);
			let outcome = stream.local_insert_text_in_slice(marker, clamped_local, op_id, text);

			(outcome, slice_lo + clamped_local)
		};

		let wire_id = self.peers.to_wire(op_id);
		let origin_left = self.peers.to_wire(outcome.origin_left);
		let origin_right = self.peers.to_wire(outcome.origin_right);

		self.emit_op(Op::InsertText {
			stream: stream_id,
			op_id: wire_id,
			origin_left,
			origin_right,
			text: text.to_owned(),
		});
		self.undo.record(
			UndoAction::InsertedText {
				stream: stream_id,
				start_id: wire_id,
				clock_len: text.len() as u32,
				text: text.to_owned(),
				byte_offset: base_offset,
			},
			track,
		);

		true
	}

	/// Insert an inline atomic embed (`U+FFFC`) into `block_id` at UTF-8 byte `offset`.
	pub fn insert_embed(
		&mut self,
		block_id: NodeId,
		offset: usize,
		kind: u16,
		attrs: Value,
		track: Track,
	) -> bool {
		let Some((stream_id, marker)) = self.block_stream_binding(block_id) else {
			return false;
		};

		let op_id = self.alloc_clock(1);
		let (outcome, base_offset) = {
			let Some(stream) = self.streams.get_mut(&stream_id) else {
				return false;
			};
			let (slice_lo, slice_hi) = stream.slice_byte_range(marker);
			let clamped_local = offset.min(slice_hi - slice_lo);
			let outcome = stream.local_insert_embed_in_slice(
				marker,
				clamped_local,
				op_id,
				kind,
				attrs.clone(),
			);

			(outcome, slice_lo + clamped_local)
		};

		let wire_id = self.peers.to_wire(op_id);
		self.emit_op(Op::InsertEmbed {
			stream: stream_id,
			op_id: wire_id,
			origin_left: self.peers.to_wire(outcome.origin_left),
			origin_right: self.peers.to_wire(outcome.origin_right),
			kind,
			attrs: attrs.clone(),
		});
		self.undo.record(
			UndoAction::InsertedEmbed {
				stream: stream_id,
				op_id: wire_id,
				kind,
				attrs,
				byte_offset: base_offset,
			},
			track,
		);

		true
	}

	/// Delete `byte_len` live UTF-8 bytes from `block_id` starting at block-relative `offset`.
	pub fn delete_text(
		&mut self,
		block_id: NodeId,
		offset: usize,
		byte_len: usize,
		track: Track,
	) -> bool {
		if byte_len == 0 {
			return false;
		}

		let Some((stream_id, marker)) = self.block_stream_binding(block_id) else {
			return false;
		};

		let outcome = {
			let Some(stream) = self.streams.get_mut(&stream_id) else {
				return false;
			};
			stream.local_delete_bytes_in_slice(marker, offset, byte_len)
		};

		if outcome.deleted_spans.is_empty() {
			return false;
		}

		for (start_id, clock_len) in outcome.deleted_spans {
			self.emit_op(Op::DeleteText {
				stream: stream_id,
				start_id: self.peers.to_wire(start_id),
				clock_len,
			});
		}

		let mut item_track = track;

		for (op_id, removed_offset, item) in outcome.removed_items {
			let anchor = Some(self.peers.to_wire(op_id));
			let action = match item {
				text::RemovedInline::Text(text) => {
					UndoAction::DeletedText {
						stream: stream_id,
						anchor,
						byte_offset: removed_offset,
						text,
					}
				}
				text::RemovedInline::Embed { kind, attrs } => {
					UndoAction::DeletedEmbed {
						stream: stream_id,
						anchor,
						kind,
						attrs: *attrs,
						byte_offset: removed_offset,
					}
				}
			};
			self.undo.record(action, item_track);

			if item_track == Track::Step {
				item_track = Track::Merge;
			}
		}

		true
	}

	/// Losslessly split `block_id` at block-relative UTF-8 byte `offset`, creating a
	/// new sibling block of type `new_kind` immediately after `block_id`.
	///
	/// Concurrent edits, deletions, and Peritext marks in the tail stay attached to
	/// the newly created tail block automatically.
	pub fn split_block(
		&mut self,
		block_id: NodeId,
		offset: usize,
		new_kind: u16,
		track: Track,
	) -> Option<NodeId> {
		let new_block = self.alloc_node_id();
		self.split_block_with_id(block_id, offset, new_block, new_kind, track)
			.then_some(new_block)
	}

	/// Losslessly split `block_id` using a caller-supplied `new_block` id.
	pub fn split_block_with_id(
		&mut self,
		block_id: NodeId,
		offset: usize,
		new_block: NodeId,
		new_kind: u16,
		track: Track,
	) -> bool {
		let Some((stream_id, marker)) = self.block_stream_binding(block_id) else {
			return false;
		};

		let Some(parent) = self.tree.get(block_id).map(|node| node.parent) else {
			return false;
		};

		self.observe_node_seq(new_block);
		let jitter = self.next_jitter();
		let new_key = self.tree.key_after(parent, block_id, jitter);
		let marker_op = self.alloc_clock(1);
		let stamp = self.tick_lamport();

		let (outcome, base_offset) = {
			let Some(stream) = self.streams.get_mut(&stream_id) else {
				return false;
			};
			let (slice_lo, slice_hi) = stream.slice_byte_range(marker);
			let clamped_local = offset.min(slice_hi - slice_lo);
			let outcome =
				stream.local_insert_split_in_slice(marker, clamped_local, marker_op, new_block);

			(outcome, slice_lo + clamped_local)
		};

		let marker_wire = self.peers.to_wire(marker_op);
		self.tree.rebind_split_node(
			new_block,
			new_kind,
			parent,
			new_key.clone(),
			stamp,
			stream_id,
			marker_wire,
		);

		self.emit_op(Op::SplitBlock {
			stream: stream_id,
			marker_id: marker_wire,
			origin_left: self.peers.to_wire(outcome.origin_left),
			origin_right: self.peers.to_wire(outcome.origin_right),
			new_block,
			kind: new_kind,
			parent,
			key: new_key,
			stamp,
		});
		self.undo.record(
			UndoAction::SplitBlock {
				stream: stream_id,
				marker_id: marker_wire,
				new_block,
				parent,
				kind: new_kind,
				split_offset: base_offset,
			},
			track,
		);

		true
	}

	/// Whether `right_block` is the immediate consecutive split slice right after
	/// `left_block` on the same [`TextStream`].
	pub fn is_adjacent_split(&self, left_block: NodeId, right_block: NodeId) -> bool {
		let Some((left_stream, left_marker)) = self.block_stream_binding(left_block) else {
			return false;
		};
		let Some((right_stream, Some(right_marker))) = self.block_stream_binding(right_block)
		else {
			return false;
		};

		if left_stream != right_stream {
			return false;
		}

		self.streams
			.get(&left_stream)
			.is_some_and(|stream| stream.next_split_marker(left_marker) == Some(right_marker))
	}

	/// Join a previously split sibling `next_block` back into its preceding block
	/// by tombstoning its `SplitMarker` and deleting `next_block` (lossless!).
	pub fn join_split_block(&mut self, next_block: NodeId, track: Track) -> bool {
		let Some((stream_id, Some(marker_wire), parent, kind)) = self
			.tree
			.get(next_block)
			.map(|node| (node.stream, node.slice_start, node.parent, node.kind.value))
		else {
			return false;
		};

		let Some(stream_id) = stream_id else {
			return false;
		};

		let marker_op = self.peers.from_wire(marker_wire);
		let split_offset = self
			.streams
			.get(&stream_id)
			.map_or(0, |stream| stream.slice_byte_range(Some(marker_op)).0);

		if let Some(stream) = self.streams.get_mut(&stream_id) {
			stream.delete_range_by_id(marker_op, 1);
		}

		self.emit_op(Op::DeleteText {
			stream: stream_id,
			start_id: marker_wire,
			clock_len: 1,
		});
		let deleted = self.set_deleted(next_block, true, Track::Untracked);
		self.undo.record(
			UndoAction::JoinedSplit {
				stream: stream_id,
				block_id: next_block,
				parent,
				kind,
				split_offset,
			},
			track,
		);

		deleted
	}

	/// Apply (add or remove) a Peritext rich-text mark over block-relative UTF-8
	/// byte range `[start, end)`.
	#[allow(clippy::too_many_arguments)]
	pub fn apply_mark(
		&mut self,
		block_id: NodeId,
		start: usize,
		end: usize,
		kind: u16,
		attrs: Value,
		expand: Expand,
		allow_overlap: bool,
		active: bool,
		track: Track,
	) -> bool {
		if start >= end {
			return false;
		}

		let Some((stream_id, marker)) = self.block_stream_binding(block_id) else {
			return false;
		};
		let mark_op = self.alloc_clock(1);
		let lamport = self.tick_lamport().lamport;
		let Some((start_anchor, end_anchor)) = self.apply_mark_to_stream(
			stream_id,
			marker,
			(mark_op, lamport),
			(start, end),
			(kind, &attrs, expand, allow_overlap, active),
		) else {
			return false;
		};

		let wire_start = WireAnchor::new(self.peers.to_wire(start_anchor.op_id), start_anchor.bias);
		let wire_end = WireAnchor::new(self.peers.to_wire(end_anchor.op_id), end_anchor.bias);

		self.emit_op(Op::ApplyMark {
			stream: stream_id,
			mark_id: self.peers.to_wire(mark_op),
			lamport,
			kind,
			attrs: attrs.clone(),
			start: wire_start,
			end: wire_end,
			expand,
			allow_overlap,
			active,
		});
		self.undo.record(
			UndoAction::AppliedMark {
				stream: stream_id,
				kind,
				attrs,
				start: wire_start,
				end: wire_end,
				expand,
				allow_overlap,
				active,
			},
			track,
		);

		true
	}

	fn apply_mark_to_stream(
		&mut self,
		stream_id: NodeId,
		marker: Option<OpId>,
		(mark_op, lamport): (OpId, u64),
		(start, end): (usize, usize),
		(kind, attrs, expand, allow_overlap, active): (u16, &Value, Expand, bool, bool),
	) -> Option<(Anchor, Anchor)> {
		let stream = self.streams.get_mut(&stream_id)?;
		let (slice_lo, slice_hi) = stream.slice_byte_range(marker);
		let slice_len = slice_hi - slice_lo;
		let local_s = start.min(slice_len);
		let local_e = end.min(slice_len);

		if local_s >= local_e {
			return None;
		}

		let (start_bias, end_bias) = mark_endpoint_biases(expand);
		let s_anchor = stream.anchor_at_slice_offset(marker, local_s, start_bias);
		let e_anchor = stream.anchor_at_slice_offset(marker, local_e, end_bias);

		stream.apply_mark(
			MarkSpan {
				id: mark_op,
				lamport,
				kind,
				attrs: attrs.clone(),
				start: s_anchor,
				end: e_anchor,
				expand,
				allow_overlap,
				active,
			},
			&self.peers,
		);

		Some((s_anchor, e_anchor))
	}

	/// Read a block's live UTF-8 text (respecting `SplitMarker` slice boundaries).
	pub fn block_text(&self, block_id: NodeId) -> Option<String> {
		let (stream_id, marker) = self.block_stream_binding(block_id)?;
		let stream = self.streams.get(&stream_id)?;

		Some(stream.slice_text(marker))
	}

	/// Read all active inline embeds inside `block_id`.
	pub fn block_embeds(&self, block_id: NodeId) -> Vec<ResolvedEmbed> {
		let Some((stream_id, marker)) = self.block_stream_binding(block_id) else {
			return Vec::new();
		};
		let Some(stream) = self.streams.get(&stream_id) else {
			return Vec::new();
		};

		stream.slice_embeds(marker)
	}

	/// Read all active Peritext marks clipped to `block_id`.
	pub fn block_marks(&self, block_id: NodeId) -> Vec<ResolvedMark> {
		let Some((stream_id, marker)) = self.block_stream_binding(block_id) else {
			return Vec::new();
		};
		let Some(stream) = self.streams.get(&stream_id) else {
			return Vec::new();
		};

		stream.slice_marks(marker, &self.peers)
	}

	/// Encode a block-relative UTF-8 byte offset as a stable wire anchor for
	/// presence carets and comments.
	pub fn relative_anchor(
		&self,
		block_id: NodeId,
		offset: usize,
		bias: Bias,
	) -> Option<(NodeId, WireAnchor)> {
		let (stream_id, marker) = self.block_stream_binding(block_id)?;
		let stream = self.streams.get(&stream_id)?;
		let anchor = stream.anchor_at_slice_offset(marker, offset, bias);

		Some((
			stream_id,
			WireAnchor::new(self.peers.to_wire(anchor.op_id), anchor.bias),
		))
	}

	/// Resolve a wire anchor back to a stream-wide UTF-8 byte offset.
	pub fn resolve_anchor(&self, stream_id: NodeId, wire: WireAnchor) -> Option<usize> {
		let stream = self.streams.get(&stream_id)?;
		let op_id = if wire.op_id.is_root() {
			OpId::ROOT
		} else {
			let peer_idx = self.peers.get_index(wire.op_id.peer)?;
			OpId::new(peer_idx, wire.op_id.clock)
		};

		Some(stream.offset_of_anchor(Anchor::new(op_id, wire.bias)))
	}

	/// Return `(stream_id, slice_start, slice_end)` in stream-wide UTF-8 bytes
	/// for a live text block.
	pub fn block_slice_range(&self, block_id: NodeId) -> Option<(NodeId, usize, usize)> {
		let (stream_id, marker) = self.block_stream_binding(block_id)?;
		let stream = self.streams.get(&stream_id)?;
		let (start, end) = stream.slice_byte_range(marker);

		Some((stream_id, start, end))
	}

	// -------------------------------------------------------------------------
	// GC-Safe Collaborative Undo & Redo
	// -------------------------------------------------------------------------

	/// Undo this peer's latest tracked step by emitting compensating CRDT operations.
	pub fn undo(&mut self) -> bool {
		let Some(actions) = self.undo.pop_undo() else {
			return false;
		};

		let mut redo_actions = Vec::with_capacity(actions.len());

		for action in actions.into_iter().rev() {
			if let Some(inverse) = self.execute_undo_action(action) {
				redo_actions.push(inverse);
			}
		}

		self.undo.push_redo(redo_actions);

		true
	}

	/// Redo this peer's latest undone step.
	pub fn redo(&mut self) -> bool {
		let Some(actions) = self.undo.pop_redo() else {
			return false;
		};

		let mut undo_actions = Vec::with_capacity(actions.len());

		for action in actions.into_iter().rev() {
			if let Some(inverse) = self.execute_undo_action(action) {
				undo_actions.push(inverse);
			}
		}

		self.undo.push_undo_restored(undo_actions);

		true
	}

	// -------------------------------------------------------------------------
	// Sync, Wire Encoding, Diffing, & Shallow Compaction
	// -------------------------------------------------------------------------

	/// Drain pending local operations as one compact binary delta frame (`CVDL`).
	///
	/// Returns an empty `Vec` if nothing changed since the previous call.
	pub fn take_delta(&mut self) -> Vec<u8> {
		if self.outbox.is_empty() {
			return Vec::new();
		}

		let ops = std::mem::take(&mut self.outbox);

		codec::delta::encode_delta(&ops)
	}

	/// Whether local operations are waiting to be drained by [`CrdtDoc::take_delta`].
	pub fn has_pending_outbox(&self) -> bool {
		!self.outbox.is_empty()
	}

	/// Encode the entire document as a deterministic, byte-identical columnar
	/// snapshot (`CVSN`).
	pub fn encode_snapshot(&self) -> Vec<u8> {
		codec::snapshot::encode_snapshot(self)
	}

	/// Decode a columnar snapshot eagerly into a new [`CrdtDoc`] for `local_peer`.
	pub fn decode_snapshot(local_peer: PeerId, bytes: &[u8]) -> Result<Self> {
		codec::snapshot::decode_snapshot(local_peer, bytes, DecodeLimits::default())
	}

	/// Decode a columnar snapshot with explicit [`DecodeLimits`].
	pub fn decode_snapshot_with_limits(
		local_peer: PeerId,
		bytes: &[u8],
		limits: DecodeLimits,
	) -> Result<Self> {
		codec::snapshot::decode_snapshot(local_peer, bytes, limits)
	}

	/// Open a snapshot lazily (sub-millisecond on 10k paragraphs), hydrating
	/// individual [`TextStream`]s only when read.
	pub fn open_lazy(local_peer: PeerId, bytes: &[u8]) -> Result<LazySnapshot> {
		LazySnapshot::open(local_peer, bytes, DecodeLimits::default())
	}

	/// Encode everything a peer at `remote_vv` is missing.
	///
	/// Uses the recent op-log for fast incremental diffs when the remote peer is
	/// close to the tip, and transparently falls back to a deterministic columnar
	/// snapshot when the peer is empty, far behind, or on an older compacted epoch.
	pub fn encode_diff(&self, remote_vv: &VersionVector) -> Vec<u8> {
		if remote_vv.is_empty() || remote_vv.epoch < self.epoch || self.recent_log_truncated {
			return self.encode_snapshot();
		}

		let missing: Vec<Op> = self
			.recent_log
			.iter()
			.filter(|operation| {
				match operation.causal_span() {
					Some((peer, clock, len)) => {
						remote_vv.clock(peer) < clock.saturating_add(len - 1)
					}
					None => true,
				}
			})
			.cloned()
			.collect();

		if missing.is_empty() {
			return codec::delta::encode_delta(&[]);
		}

		codec::delta::encode_delta(&missing)
	}

	/// Apply an incoming binary update — automatically handling BOTH compact live
	/// delta frames (`CVDL`) and full columnar snapshots (`CVSN`)!
	///
	/// Out-of-order operations are buffered in [`PendingQueue`] until their causal
	/// dependencies arrive; duplicate operations are safely ignored.
	pub fn apply_update(&mut self, bytes: &[u8]) -> Result<ApplySummary> {
		if bytes.is_empty() {
			return Ok(ApplySummary {
				applied_ops: 0,
				pending_ops: self.pending.len(),
				changed: false,
			});
		}

		if bytes.len() >= 4 && bytes[..4] == codec::SNAPSHOT_MAGIC {
			return self.merge_snapshot_bytes(bytes);
		}

		let ops = codec::delta::decode_delta(bytes, self.limits)?;
		let mut summary = ApplySummary::default();
		let mut any_applied = false;

		for operation in ops {
			if self.try_apply_remote_op(operation, &mut summary) {
				any_applied = true;
			}
		}

		if any_applied && !self.pending.is_empty() {
			self.drain_pending(&mut summary);
		}

		summary.pending_ops = self.pending.len();

		Ok(summary)
	}

	/// Reclaim tombstoned text runs and compact live UTF-8 buffers across all streams.
	///
	/// Safe to call at any time, even with active [`UndoHistory`].
	pub fn compact_gc(&mut self) -> usize {
		let mut reclaimed = 0usize;

		for stream in self.streams.values_mut() {
			reclaimed += stream.compact_gc();
		}

		reclaimed
	}

	/// Perform shallow epoch compaction: reclaim tombstoned text runs, purge
	/// deleted tree nodes, bump `epoch`, and reset the peer table and version
	/// vector to only peers still referenced by live nodes, runs, or marks.
	///
	/// Prevents unbounded peer-table and version-vector growth after millions of
	/// ephemeral peers or short-lived AI agents have edited a long-lived room.
	pub fn compact_epoch(&mut self) -> usize {
		let mut reclaimed_runs = 0usize;

		for stream in self.streams.values_mut() {
			reclaimed_runs += stream.purge_tombstones();
		}

		let purged_nodes = self.tree.purge_deleted();

		// Remove streams whose owning nodes were all purged.
		let mut active_streams: Vec<NodeId> = self
			.tree
			.nodes
			.values()
			.filter_map(|node| node.stream)
			.collect();
		sort::sort_unstable(&mut active_streams);
		active_streams.dedup();
		self.streams
			.retain(|stream_id, _| active_streams.binary_search(stream_id).is_ok());

		self.compact_peers();
		self.epoch = self.epoch.saturating_add(1);
		self.recent_log.clear();
		self.recent_log_truncated = true;

		reclaimed_runs + purged_nodes
	}

	fn compact_peers(&mut self) {
		let used = self.collect_used_peers();
		let retained_count = used.iter().filter(|&&active| active).count();

		if retained_count == self.peers.len() {
			return;
		}

		let (remap, new_peers, new_frontier) = self.rebuild_peer_tables(&used, retained_count);

		for stream in self.streams.values_mut() {
			stream.remap_peers(&remap);
		}

		self.local_idx = remap[self.local_idx.as_usize()];
		self.peers = new_peers;
		self.frontier = new_frontier;
	}

	fn collect_used_peers(&self) -> Vec<bool> {
		let mut used = vec![false; self.peers.len()];

		if let Some(slot) = used.get_mut(self.local_idx.as_usize()) {
			*slot = true;
		}

		for stream in self.streams.values() {
			stream.collect_referenced_peers(&mut used);
		}

		for node in self.tree.nodes.values() {
			self.mark_slice_peer(node.slice_start, &mut used);
		}

		used
	}

	fn mark_slice_peer(&self, slice_start: Option<WireOpId>, used: &mut [bool]) {
		let Some(wire) = slice_start else {
			return;
		};

		if wire.is_root() {
			return;
		}

		if let Some(idx) = self.peers.get_index(wire.peer)
			&& let Some(slot) = used.get_mut(idx.as_usize())
		{
			*slot = true;
		}
	}

	fn rebuild_peer_tables(
		&self,
		used: &[bool],
		retained_count: usize,
	) -> (Vec<PeerIdx>, PeerTable, DenseVersionVector) {
		let mut remap = vec![PeerIdx(peer::NONE_INDEX); used.len()];
		let mut new_peers = PeerTable::with_capacity(retained_count);
		let mut new_frontier = DenseVersionVector::new();

		for (old_raw, &active) in used.iter().enumerate() {
			if !active {
				continue;
			}

			let old_idx = PeerIdx(old_raw as u32);
			let new_idx = new_peers.intern(self.peers.peer_id(old_idx));
			remap[old_raw] = new_idx;

			let clock = self.frontier.clock(old_idx);

			if clock > 0 {
				new_frontier.observe(new_idx, clock);
			}
		}

		(remap, new_peers, new_frontier)
	}

	// -------------------------------------------------------------------------
	// Internal helpers
	// -------------------------------------------------------------------------

	fn alloc_node_id(&mut self) -> NodeId {
		let node_id = NodeId::new(self.local_peer, self.next_node_seq);
		self.next_node_seq = self.next_node_seq.saturating_add(1);

		node_id
	}

	fn observe_node_seq(&mut self, node_id: NodeId) {
		if node_id.peer == self.local_peer && node_id.seq >= self.next_node_seq {
			self.next_node_seq = node_id.seq.saturating_add(1);
		}
	}

	fn alloc_clock(&mut self, units: u32) -> OpId {
		let span = units.max(1);
		let op_id = OpId::new(self.local_idx, self.next_clock);
		self.next_clock = self.next_clock.saturating_add(span);
		self.frontier.observe(self.local_idx, self.next_clock - 1);

		op_id
	}

	fn tick_lamport(&mut self) -> LamportStamp {
		self.lamport = self.lamport.saturating_add(1);

		LamportStamp::new(self.lamport, self.local_peer)
	}

	const fn next_jitter(&self) -> u64 {
		// Unique per peer so concurrent peers inserting into the same gap never
		// collide on identical FracKeys.
		self.local_peer.get()
	}

	/// Control whether newly applied/emitted operations are mirrored into the
	/// bounded recent-op log used for fast incremental diffs.
	///
	/// Disabling this during bulk seeding avoids cloning every seeded [`Op`]
	/// while keeping `encode_diff` sound (it falls back to a columnar snapshot).
	pub fn set_record_recent_log(&mut self, record: bool) {
		if !record {
			self.recent_log.clear();
			self.recent_log_truncated = true;
		}
	}

	fn emit_op(&mut self, operation: Op) {
		if !self.recent_log_truncated {
			if self.recent_log.len() >= RECENT_OP_LOG_CAP {
				self.recent_log.clear();
				self.recent_log_truncated = true;
			} else {
				self.recent_log.push(operation.clone());
			}
		}

		self.outbox.push(operation);
	}

	fn block_stream_binding(&self, block_id: NodeId) -> Option<(NodeId, Option<OpId>)> {
		let node = self.tree.get(block_id)?;

		if node.deleted.value {
			return None;
		}

		let stream_id = node.stream?;
		let marker = node.slice_start.map(|wire| {
			self.peers
				.get_index(wire.peer)
				.map_or(OpId::ROOT, |idx| OpId::new(idx, wire.clock))
		});

		Some((stream_id, marker))
	}
}

const fn mark_endpoint_biases(expand: Expand) -> (Bias, Bias) {
	let start_bias = match expand {
		Expand::Before | Expand::Both => Bias::Right,
		Expand::After | Expand::None => Bias::Left,
	};
	let end_bias = match expand {
		Expand::After | Expand::Both => Bias::Left,
		Expand::Before | Expand::None => Bias::Right,
	};

	(start_bias, end_bias)
}

/// Merge multiple binary updates (compact deltas `CVDL` and/or columnar
/// snapshots `CVSN`) into a single binary update.
///
/// When every input is a delta frame, all operations are validated and spliced
/// directly into one delta frame without constructing a temporary document or
/// decoding `Vec<Op>`. If any input is a columnar snapshot, the updates are
/// merged into a canonical snapshot.
pub fn merge_updates(updates: &[&[u8]], limits: DecodeLimits) -> Result<Vec<u8>> {
	let has_snapshot = updates
		.iter()
		.any(|bytes| bytes.len() >= 4 && bytes[..4] == codec::SNAPSHOT_MAGIC);

	if !has_snapshot {
		return codec::delta::merge_deltas(updates, limits);
	}

	let peer = PeerId::new(1)?;
	let mut merged = CrdtDoc::new(peer);
	merged.set_decode_limits(limits);

	for bytes in updates {
		merged.apply_update(bytes)?;
	}

	Ok(merged.encode_snapshot())
}
