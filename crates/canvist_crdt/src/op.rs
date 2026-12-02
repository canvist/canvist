//! Typed CRDT operations and bounded causal out-of-order delivery queue.

use crate::frac::FracKey;
use crate::peer::LamportStamp;
use crate::peer::NodeId;
use crate::peer::PeerId;
use crate::peer::WireOpId;
use crate::text::Bias;
use crate::text::Expand;
use crate::tree::PropKey;
use crate::value::Value;

/// Wire-portable relative anchor inside a text stream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct WireAnchor {
	/// External operation id (or [`WireOpId::ROOT`]).
	pub op_id: WireOpId,
	/// Attachment side.
	pub bias: Bias,
}

impl WireAnchor {
	/// Create a wire anchor.
	pub const fn new(op_id: WireOpId, bias: Bias) -> Self {
		Self { op_id, bias }
	}
}

/// Wire-portable CRDT operation exchanged in live deltas and state-vector diffs.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
	/// Create a block or scene node in the unified [`MovableTree`](crate::tree::MovableTree).
	InsertNode {
		/// Globally unique node identifier.
		node_id: NodeId,
		/// Application-defined block or scene node type.
		kind: u16,
		/// Initial parent (`NodeId::ROOT` for top-level blocks or pages).
		parent: NodeId,
		/// Fractional ordering key among siblings.
		key: FracKey,
		/// Lamport creation timestamp.
		stamp: LamportStamp,
		/// Optional initial text stream id and content.
		initial_text: Option<(WireOpId, String)>,
		/// Optional stream + split-marker binding (for split tail blocks).
		slice_binding: Option<(NodeId, WireOpId)>,
	},
	/// Move or reorder a node (zero-copy, preserves concurrent edits inside subtree).
	MoveNode {
		/// Node being moved.
		node_id: NodeId,
		/// Target parent.
		parent: NodeId,
		/// Target fractional ordering key.
		key: FracKey,
		/// Lamport move timestamp (breaks cycles commutatively).
		stamp: LamportStamp,
	},
	/// Tombstone or resurrect (undo) a node.
	SetDeleted {
		/// Target node.
		node_id: NodeId,
		/// Whether the node is deleted.
		deleted: bool,
		/// Lamport timestamp.
		stamp: LamportStamp,
	},
	/// Change a node's type (e.g. paragraph -> heading).
	SetKind {
		/// Target node.
		node_id: NodeId,
		/// New type identifier.
		kind: u16,
		/// Lamport timestamp.
		stamp: LamportStamp,
	},
	/// Set or clear (`Value::Null`) a node property or block attribute.
	SetProp {
		/// Target node.
		node_id: NodeId,
		/// Fast slot or named attribute key.
		key: PropKey,
		/// Typed unboxed value.
		value: Value,
		/// Lamport timestamp.
		stamp: LamportStamp,
	},
	/// Insert UTF-8 text into a text stream using `FugueMax` origins.
	InsertText {
		/// Owning stream id.
		stream: NodeId,
		/// Starting wire operation id (consumes `text.len()` clock units).
		op_id: WireOpId,
		/// Left `FugueMax` origin.
		origin_left: WireOpId,
		/// Right `FugueMax` origin.
		origin_right: WireOpId,
		/// UTF-8 payload.
		text: String,
	},
	/// Insert an inline atomic embed (`U+FFFC`) into a text stream.
	InsertEmbed {
		/// Owning stream id.
		stream: NodeId,
		/// Operation id (`1` clock unit).
		op_id: WireOpId,
		/// Left `FugueMax` origin.
		origin_left: WireOpId,
		/// Right `FugueMax` origin.
		origin_right: WireOpId,
		/// Embed type id.
		kind: u16,
		/// Embed attributes.
		attrs: Value,
	},
	/// Insert a first-class Notion-style `SplitMarker` + create the tail block atomically.
	SplitBlock {
		/// Owning text stream id.
		stream: NodeId,
		/// Marker operation id (`1` clock unit).
		marker_id: WireOpId,
		/// Left `FugueMax` origin in `stream`.
		origin_left: WireOpId,
		/// Right `FugueMax` origin in `stream`.
		origin_right: WireOpId,
		/// New tail block node id.
		new_block: NodeId,
		/// New tail block type id.
		kind: u16,
		/// Parent of the new tail block.
		parent: NodeId,
		/// Fractional ordering key of the new tail block.
		key: FracKey,
		/// Lamport creation timestamp for `new_block`.
		stamp: LamportStamp,
	},
	/// Delete `clock_len` logical units starting at `start_id` inside `stream`.
	DeleteText {
		/// Owning stream id.
		stream: NodeId,
		/// First operation id to tombstone.
		start_id: WireOpId,
		/// Number of logical clock units to delete.
		clock_len: u32,
	},
	/// Add or remove a Peritext rich-text mark span (supports overlapping marks).
	ApplyMark {
		/// Owning stream id.
		stream: NodeId,
		/// Globally unique mark operation id.
		mark_id: WireOpId,
		/// Causal Lamport timestamp ordering mark application across peers.
		lamport: u64,
		/// Mark type id.
		kind: u16,
		/// Mark attributes.
		attrs: Value,
		/// Inclusive start anchor.
		start: WireAnchor,
		/// Exclusive end anchor.
		end: WireAnchor,
		/// Edge expansion behavior.
		expand: Expand,
		/// Whether same-kind marks may overlap.
		allow_overlap: bool,
		/// `true` adds the mark; `false` removes matching marks over the range.
		active: bool,
	},
}

impl Op {
	/// Primary causal `(PeerId, clock, clock_len)` produced by this operation, if any.
	pub fn causal_span(&self) -> Option<(PeerId, u32, u32)> {
		match self {
			Self::InsertNode {
				initial_text: Some((op_id, text)),
				..
			} => Some((op_id.peer, op_id.clock, text.len().max(1) as u32)),
			Self::InsertText { op_id, text, .. } => {
				Some((op_id.peer, op_id.clock, text.len().max(1) as u32))
			}
			Self::InsertEmbed { op_id, .. } => Some((op_id.peer, op_id.clock, 1)),
			Self::SplitBlock { marker_id, .. } => Some((marker_id.peer, marker_id.clock, 1)),
			Self::ApplyMark { mark_id, .. } => Some((mark_id.peer, mark_id.clock, 1)),
			Self::InsertNode {
				initial_text: None, ..
			}
			| Self::MoveNode { .. }
			| Self::SetDeleted { .. }
			| Self::SetKind { .. }
			| Self::SetProp { .. }
			| Self::DeleteText { .. } => None,
		}
	}

	/// Maximum Lamport timestamp carried by this operation, if any.
	pub const fn lamport(&self) -> u64 {
		match self {
			Self::InsertNode { stamp, .. }
			| Self::MoveNode { stamp, .. }
			| Self::SetDeleted { stamp, .. }
			| Self::SetKind { stamp, .. }
			| Self::SetProp { stamp, .. }
			| Self::SplitBlock { stamp, .. } => stamp.lamport,
			Self::ApplyMark { lamport, .. } => *lamport,
			Self::InsertText { .. } | Self::InsertEmbed { .. } | Self::DeleteText { .. } => 0,
		}
	}
}

/// Default cap on queued out-of-order operations waiting for missing dependencies.
pub const DEFAULT_MAX_PENDING_OPS: usize = 65_536;

/// Bounded buffer holding out-of-order operations until their causal dependencies arrive.
#[derive(Clone, Debug)]
pub struct PendingQueue {
	ops: Vec<Op>,
	limit: usize,
}

impl Default for PendingQueue {
	fn default() -> Self {
		Self::new(DEFAULT_MAX_PENDING_OPS)
	}
}

impl PendingQueue {
	/// Create a queue bounded to `limit` pending operations.
	pub const fn new(limit: usize) -> Self {
		Self {
			ops: Vec::new(),
			limit,
		}
	}

	/// Number of operations currently waiting for dependencies.
	pub fn len(&self) -> usize {
		self.ops.len()
	}

	/// Whether no operations are waiting.
	pub fn is_empty(&self) -> bool {
		self.ops.is_empty()
	}

	/// Queue an operation if capacity allows. Returns `false` if the queue is full.
	pub fn push(&mut self, operation: Op) -> bool {
		if self.ops.len() >= self.limit {
			return false;
		}

		self.ops.push(operation);

		true
	}

	/// Take all queued operations to re-attempt integration.
	pub fn drain_all(&mut self) -> Vec<Op> {
		std::mem::take(&mut self.ops)
	}
}
