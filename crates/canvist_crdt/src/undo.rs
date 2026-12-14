//! GC-safe compensating collaborative undo and redo.
//!
//! Unlike `yrs::UndoManager` (which keeps raw pointers to tombstoned items and
//! requires `skip_gc: true` on scenes to avoid use-after-free segfaults), every
//! undo step here emits fresh compensating CRDT operations. Garbage collection
//! can stay enabled at all times, and [`Track::Merge`] coalesces repeated prop
//! updates (such as 60–120fps canvas drags) into a single `O(1)` undo entry.

use crate::frac::FracKey;
use crate::peer::NodeId;
use crate::peer::WireOpId;
use crate::text::Expand;
use crate::tree::PropKey;
use crate::value::Value;

/// Maximum undo stack depth retained per peer by default.
pub const DEFAULT_MAX_UNDO_DEPTH: usize = 512;

/// Controls how a local mutation is grouped into collaborative undo history.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Track {
	/// Start a new undo step.
	#[default]
	Step,
	/// Merge into the current undo step (e.g. typing a word or dragging a shape).
	Merge,
	/// Do not record in undo history (e.g. seeding or automatic schema repairs).
	Untracked,
}

/// One reversible local action stored on the peer's undo or redo stack.
#[derive(Clone, Debug)]
pub enum UndoAction {
	/// Reverse a node creation by deleting `node_id` (redo resurrects it).
	CreatedNode {
		/// Created node id.
		node_id: NodeId,
	},
	/// Reverse a node move by moving back to `(old_parent, old_key)`.
	MovedNode {
		/// Moved node id.
		node_id: NodeId,
		/// Parent before the move.
		old_parent: NodeId,
		/// Ordering key before the move.
		old_key: FracKey,
		/// Parent after the move (for redo).
		new_parent: NodeId,
		/// Ordering key after the move (for redo).
		new_key: FracKey,
	},
	/// Reverse a node deletion or resurrection.
	ChangedDeleted {
		/// Target node id.
		node_id: NodeId,
		/// Deleted state before the edit.
		old_deleted: bool,
		/// Deleted state after the edit.
		new_deleted: bool,
	},
	/// Reverse a node type change.
	ChangedKind {
		/// Target node id.
		node_id: NodeId,
		/// Type id before the edit.
		old_kind: u16,
		/// Type id after the edit.
		new_kind: u16,
	},
	/// Reverse a property or attribute change (coalesced under [`Track::Merge`]).
	ChangedProp {
		/// Target node id.
		node_id: NodeId,
		/// Property slot or attribute name.
		key: PropKey,
		/// Value before the edit (`Value::Null` if absent).
		old_value: Value,
		/// Value after the edit.
		new_value: Value,
	},
	/// Reverse a text insertion by deleting `(start_id, clock_len)`.
	InsertedText {
		/// Owning stream id.
		stream: NodeId,
		/// First inserted operation id.
		start_id: WireOpId,
		/// Number of logical units inserted.
		clock_len: u32,
		/// UTF-8 text inserted (saved for redo).
		text: String,
		/// Stream byte offset at insertion time (saved for redo).
		byte_offset: usize,
	},
	/// Reverse a text deletion by re-inserting `text` at `anchor` (or `byte_offset`).
	DeletedText {
		/// Owning stream id.
		stream: NodeId,
		/// Tombstoned operation id tracking the exact position across concurrent edits.
		anchor: Option<WireOpId>,
		/// Fallback stream byte offset if `anchor` was epoch-compacted away.
		byte_offset: usize,
		/// Removed UTF-8 text.
		text: String,
	},
	/// Reverse an inline embed insertion by deleting `op_id` (redo re-inserts it).
	InsertedEmbed {
		/// Owning stream id.
		stream: NodeId,
		/// Inserted embed operation id.
		op_id: WireOpId,
		/// Embed kind tag.
		kind: u16,
		/// Embed attributes payload.
		attrs: Value,
		/// Stream byte offset at insertion time.
		byte_offset: usize,
	},
	/// Reverse an inline embed deletion by re-inserting it at `anchor` (or `byte_offset`).
	DeletedEmbed {
		/// Owning stream id.
		stream: NodeId,
		/// Tombstoned embed operation id tracking exact position across concurrent edits.
		anchor: Option<WireOpId>,
		/// Embed kind tag.
		kind: u16,
		/// Embed attributes payload.
		attrs: Value,
		/// Fallback stream byte offset if `anchor` was compacted away.
		byte_offset: usize,
	},
	/// Reverse a block split by tombstoning `marker_id` and deleting `new_block`.
	SplitBlock {
		/// Owning stream id.
		stream: NodeId,
		/// Inserted split marker id.
		marker_id: WireOpId,
		/// Newly created tail block id.
		new_block: NodeId,
		/// Parent container of `new_block`.
		parent: NodeId,
		/// Node kind of `new_block`.
		kind: u16,
		/// Stream-wide byte offset of the split point (for redo).
		split_offset: usize,
	},
	/// Reverse a lossless split join by re-splitting `stream` at `split_offset`.
	JoinedSplit {
		/// Owning stream id.
		stream: NodeId,
		/// Tail block id to resurrect.
		block_id: NodeId,
		/// Parent container of `block_id`.
		parent: NodeId,
		/// Node kind of `block_id`.
		kind: u16,
		/// Stream-wide byte offset of the split point.
		split_offset: usize,
	},
	/// Reverse a mark application by emitting the inverse mark operation over
	/// the exact original Peritext anchors.
	AppliedMark {
		/// Owning stream id.
		stream: NodeId,
		/// Mark type id.
		kind: u16,
		/// Mark attributes.
		attrs: Value,
		/// Stable Peritext start anchor.
		start: crate::op::WireAnchor,
		/// Stable Peritext end anchor.
		end: crate::op::WireAnchor,
		/// Expansion rule.
		expand: Expand,
		/// Overlap flag.
		allow_overlap: bool,
		/// Whether the original op activated (`true`) or removed (`false`) the mark.
		active: bool,
	},
}

/// Per-peer collaborative undo/redo stack with drag & typing coalescing.
#[derive(Clone, Debug)]
pub struct UndoHistory {
	undo_stack: Vec<Vec<UndoAction>>,
	redo_stack: Vec<Vec<UndoAction>>,
	max_depth: usize,
}

impl Default for UndoHistory {
	fn default() -> Self {
		Self::new(DEFAULT_MAX_UNDO_DEPTH)
	}
}

impl UndoHistory {
	/// Create a history capped at `max_depth` steps.
	pub const fn new(max_depth: usize) -> Self {
		Self {
			undo_stack: Vec::new(),
			redo_stack: Vec::new(),
			max_depth,
		}
	}

	/// Whether the top undo action can coalesce a `Track::Merge` property write
	/// for `(node_id, key)` without capturing a fresh `old_value`.
	pub(crate) fn can_coalesce_prop(&self, node_id: NodeId, key: &PropKey) -> bool {
		matches!(
			self.undo_stack.last().and_then(|group| group.last()),
			Some(UndoAction::ChangedProp {
				node_id: prev_node,
				key: prev_key,
				..
			}) if *prev_node == node_id && prev_key == key
		)
	}

	/// Overwrite the top coalesced `ChangedProp` entry's `new_value` in place.
	pub(crate) fn update_coalesced_prop(&mut self, value: &Value) {
		self.redo_stack.clear();

		if let Some(UndoAction::ChangedProp { new_value, .. }) = self
			.undo_stack
			.last_mut()
			.and_then(|group| group.last_mut())
		{
			new_value.assign_from(value);
		}
	}

	/// Record `action` according to `track`.
	pub fn record(&mut self, action: UndoAction, track: Track) {
		if track == Track::Untracked {
			return;
		}

		self.redo_stack.clear();

		if track == Track::Merge
			&& let Some(group) = self.undo_stack.last_mut()
		{
			if let Err(unmerged) = try_coalesce_action(group, action) {
				group.push(unmerged);
			}

			return;
		}

		self.undo_stack.push(vec![action]);

		if self.undo_stack.len() > self.max_depth {
			self.undo_stack.remove(0);
		}
	}

	/// Pop the latest undo group, if any.
	pub fn pop_undo(&mut self) -> Option<Vec<UndoAction>> {
		self.undo_stack.pop()
	}

	/// Push a reversed group onto the redo stack after executing an undo.
	pub fn push_redo(&mut self, actions: Vec<UndoAction>) {
		if actions.is_empty() {
			return;
		}

		self.redo_stack.push(actions);
	}

	/// Pop the latest redo group, if any.
	pub fn pop_redo(&mut self) -> Option<Vec<UndoAction>> {
		self.redo_stack.pop()
	}

	/// Push a group back onto the undo stack after executing a redo.
	pub fn push_undo_restored(&mut self, actions: Vec<UndoAction>) {
		if actions.is_empty() {
			return;
		}

		self.undo_stack.push(actions);
	}

	/// Whether at least one undo step is available.
	pub fn can_undo(&self) -> bool {
		!self.undo_stack.is_empty()
	}

	/// Whether at least one redo step is available.
	pub fn can_redo(&self) -> bool {
		!self.redo_stack.is_empty()
	}

	/// Number of steps currently on the undo stack.
	pub fn undo_len(&self) -> usize {
		self.undo_stack.len()
	}

	/// Clear both stacks.
	pub fn clear(&mut self) {
		self.undo_stack.clear();
		self.redo_stack.clear();
	}
}

/// Coalesce consecutive merged drag/prop updates or contiguous typing into one
/// entry by value so 100,000 drag frames allocate `O(1)` undo memory.
fn try_coalesce_action(group: &mut [UndoAction], next: UndoAction) -> Result<(), UndoAction> {
	let Some(last) = group.last_mut() else {
		return Err(next);
	};

	match (last, next) {
		(
			UndoAction::ChangedProp {
				node_id: prev_node,
				key: prev_key,
				new_value: prev_new,
				..
			},
			UndoAction::ChangedProp {
				node_id: next_node,
				key: next_key,
				new_value: next_new,
				..
			},
		) if *prev_node == next_node && *prev_key == next_key => {
			*prev_new = next_new;
			Ok(())
		}
		(
			UndoAction::MovedNode {
				node_id: prev_node,
				new_parent: prev_parent,
				new_key: prev_key,
				..
			},
			UndoAction::MovedNode {
				node_id: next_node,
				new_parent: next_parent,
				new_key: next_key,
				..
			},
		) if *prev_node == next_node => {
			*prev_parent = next_parent;
			*prev_key = next_key;
			Ok(())
		}
		(
			UndoAction::InsertedText {
				stream: prev_stream,
				start_id: prev_start,
				clock_len: prev_len,
				text: prev_text,
				..
			},
			UndoAction::InsertedText {
				stream: next_stream,
				start_id: next_start,
				clock_len: next_len,
				text: next_text,
				..
			},
		) if *prev_stream == next_stream
			&& prev_start.peer == next_start.peer
			&& prev_start.clock.saturating_add(*prev_len) == next_start.clock =>
		{
			*prev_len += next_len;
			prev_text.push_str(&next_text);
			Ok(())
		}
		(_, unmerged) => Err(unmerged),
	}
}
