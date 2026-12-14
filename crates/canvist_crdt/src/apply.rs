//! Remote operation integration, snapshot merging, causal pending queue
//! draining, and compensating local undo execution for [`CrdtDoc`].

use crate::ApplySummary;
use crate::CrdtDoc;
use crate::RECENT_OP_LOG_CAP;
use crate::Result;
use crate::codec;
use crate::frac::FracKey;
use crate::op::Op;
use crate::op::WireAnchor;
use crate::peer::LamportStamp;
use crate::peer::NodeId;
use crate::peer::OpId;
use crate::peer::PeerTable;
use crate::peer::WireOpId;
use crate::text;
use crate::text::Anchor;
use crate::text::Bias;
use crate::text::Expand;
use crate::text::MarkSpan;
use crate::text::TextStream;
use crate::tree::PropKey;
use crate::tree::TreeNode;
use crate::undo::Track;
use crate::undo::UndoAction;
use crate::value::Value;

impl CrdtDoc {
	/// Execute one local compensating undo/redo action and return its inverse.
	pub(crate) fn execute_undo_action(&mut self, action: UndoAction) -> Option<UndoAction> {
		match action {
			UndoAction::CreatedNode { node_id } => Some(self.undo_created_node(node_id)),
			UndoAction::MovedNode {
				node_id,
				old_parent,
				old_key,
				new_parent,
				new_key,
			} => Some(self.undo_moved_node(node_id, old_parent, old_key, new_parent, new_key)),
			UndoAction::ChangedDeleted {
				node_id,
				old_deleted,
				new_deleted,
			} => Some(self.undo_changed_deleted(node_id, old_deleted, new_deleted)),
			UndoAction::ChangedKind {
				node_id,
				old_kind,
				new_kind,
			} => Some(self.undo_changed_kind(node_id, old_kind, new_kind)),
			UndoAction::ChangedProp {
				node_id,
				key,
				old_value,
				new_value,
			} => Some(self.undo_changed_prop(node_id, key, old_value, new_value)),
			UndoAction::InsertedText {
				stream,
				start_id,
				clock_len,
				text,
				byte_offset,
			} => Some(self.undo_inserted_text(stream, start_id, clock_len, text, byte_offset)),
			UndoAction::DeletedText {
				stream,
				anchor,
				byte_offset,
				text,
			} => self.undo_deleted_text(stream, anchor, byte_offset, text),
			UndoAction::InsertedEmbed {
				stream,
				op_id,
				kind,
				attrs,
				byte_offset,
			} => Some(self.undo_inserted_embed(stream, op_id, kind, attrs, byte_offset)),
			UndoAction::DeletedEmbed {
				stream,
				anchor,
				kind,
				attrs,
				byte_offset,
			} => self.undo_deleted_embed(stream, anchor, kind, attrs, byte_offset),
			UndoAction::SplitBlock {
				stream,
				marker_id,
				new_block,
				parent,
				kind,
				split_offset,
			} => {
				Some(self.undo_split_block(
					stream,
					marker_id,
					new_block,
					parent,
					kind,
					split_offset,
				))
			}
			UndoAction::JoinedSplit {
				stream,
				block_id,
				parent,
				kind,
				split_offset,
			} => self.undo_joined_split(stream, block_id, parent, kind, split_offset),
			UndoAction::AppliedMark {
				stream,
				kind,
				attrs,
				start,
				end,
				expand,
				allow_overlap,
				active,
			} => {
				self.undo_applied_mark(
					stream,
					kind,
					attrs,
					start,
					end,
					expand,
					allow_overlap,
					active,
				)
			}
		}
	}

	fn undo_created_node(&mut self, node_id: NodeId) -> UndoAction {
		self.set_deleted(node_id, true, Track::Untracked);
		self.note_node_change(node_id);

		UndoAction::ChangedDeleted {
			node_id,
			old_deleted: false,
			new_deleted: true,
		}
	}

	fn undo_moved_node(
		&mut self,
		node_id: NodeId,
		old_parent: NodeId,
		old_key: FracKey,
		new_parent: NodeId,
		new_key: FracKey,
	) -> UndoAction {
		self.move_node_with_key(node_id, old_parent, old_key.clone(), Track::Untracked);
		self.note_node_change(node_id);

		UndoAction::MovedNode {
			node_id,
			old_parent: new_parent,
			old_key: new_key,
			new_parent: old_parent,
			new_key: old_key,
		}
	}

	fn undo_changed_deleted(
		&mut self,
		node_id: NodeId,
		old_deleted: bool,
		new_deleted: bool,
	) -> UndoAction {
		self.set_deleted(node_id, old_deleted, Track::Untracked);
		self.note_node_change(node_id);

		UndoAction::ChangedDeleted {
			node_id,
			old_deleted: new_deleted,
			new_deleted: old_deleted,
		}
	}

	fn undo_changed_kind(&mut self, node_id: NodeId, old_kind: u16, new_kind: u16) -> UndoAction {
		self.set_kind(node_id, old_kind, Track::Untracked);
		self.note_node_change(node_id);

		UndoAction::ChangedKind {
			node_id,
			old_kind: new_kind,
			new_kind: old_kind,
		}
	}

	fn undo_changed_prop(
		&mut self,
		node_id: NodeId,
		key: PropKey,
		old_value: Value,
		new_value: Value,
	) -> UndoAction {
		self.set_prop(node_id, key.clone(), old_value.clone(), Track::Untracked);
		self.note_prop_change(node_id, key.clone());

		UndoAction::ChangedProp {
			node_id,
			key,
			old_value: new_value,
			new_value: old_value,
		}
	}

	fn undo_inserted_text(
		&mut self,
		stream: NodeId,
		start_id: WireOpId,
		clock_len: u32,
		text: String,
		byte_offset: usize,
	) -> UndoAction {
		let op = self.peers.from_wire(start_id);

		if let Some(text_stream) = self.streams.get_mut(&stream) {
			text_stream.delete_range_by_id(op, clock_len);
		}

		self.emit_op(Op::DeleteText {
			stream,
			start_id,
			clock_len,
		});
		self.note_stream_change(stream);

		UndoAction::DeletedText {
			stream,
			anchor: Some(start_id),
			byte_offset,
			text,
		}
	}

	fn undo_deleted_text(
		&mut self,
		stream: NodeId,
		anchor: Option<WireOpId>,
		byte_offset: usize,
		text: String,
	) -> Option<UndoAction> {
		if text.is_empty() {
			return None;
		}

		let resolved_offset = anchor
			.and_then(|wire| self.resolve_anchor(stream, WireAnchor::new(wire, Bias::Left)))
			.unwrap_or(byte_offset);
		let op_id = self.alloc_clock(text.len() as u32);
		let outcome = {
			let text_stream = self.streams.get_mut(&stream)?;
			let clamped = resolved_offset.min(text_stream.live_len());
			text_stream.local_insert_text(clamped, op_id, &text)
		};
		let wire_id = self.peers.to_wire(op_id);
		self.emit_op(Op::InsertText {
			stream,
			op_id: wire_id,
			origin_left: self.peers.to_wire(outcome.origin_left),
			origin_right: self.peers.to_wire(outcome.origin_right),
			text: text.clone(),
		});
		self.note_stream_change(stream);

		Some(UndoAction::InsertedText {
			stream,
			start_id: wire_id,
			clock_len: text.len() as u32,
			text,
			byte_offset: resolved_offset,
		})
	}

	fn undo_inserted_embed(
		&mut self,
		stream: NodeId,
		op_id: WireOpId,
		kind: u16,
		attrs: Value,
		byte_offset: usize,
	) -> UndoAction {
		let op = self.peers.from_wire(op_id);

		if let Some(text_stream) = self.streams.get_mut(&stream) {
			text_stream.delete_range_by_id(op, 1);
		}

		self.emit_op(Op::DeleteText {
			stream,
			start_id: op_id,
			clock_len: 1,
		});
		self.note_stream_change(stream);

		UndoAction::DeletedEmbed {
			stream,
			anchor: Some(op_id),
			kind,
			attrs,
			byte_offset,
		}
	}

	fn undo_deleted_embed(
		&mut self,
		stream: NodeId,
		anchor: Option<WireOpId>,
		kind: u16,
		attrs: Value,
		byte_offset: usize,
	) -> Option<UndoAction> {
		let resolved_offset = anchor
			.and_then(|wire| self.resolve_anchor(stream, WireAnchor::new(wire, Bias::Left)))
			.unwrap_or(byte_offset);
		let op_id = self.alloc_clock(1);
		let outcome = {
			let text_stream = self.streams.get_mut(&stream)?;
			let clamped = resolved_offset.min(text_stream.live_len());
			text_stream.local_insert_embed(clamped, op_id, kind, attrs.clone())
		};
		let wire_id = self.peers.to_wire(op_id);
		self.emit_op(Op::InsertEmbed {
			stream,
			op_id: wire_id,
			origin_left: self.peers.to_wire(outcome.origin_left),
			origin_right: self.peers.to_wire(outcome.origin_right),
			kind,
			attrs: attrs.clone(),
		});
		self.note_stream_change(stream);

		Some(UndoAction::InsertedEmbed {
			stream,
			op_id: wire_id,
			kind,
			attrs,
			byte_offset: resolved_offset,
		})
	}

	fn undo_split_block(
		&mut self,
		stream: NodeId,
		marker_id: WireOpId,
		new_block: NodeId,
		parent: NodeId,
		kind: u16,
		split_offset: usize,
	) -> UndoAction {
		let op = self.peers.from_wire(marker_id);
		let live_offset = self
			.streams
			.get(&stream)
			.map_or(split_offset, |s| s.slice_byte_range(Some(op)).0);

		if let Some(text_stream) = self.streams.get_mut(&stream) {
			text_stream.delete_range_by_id(op, 1);
		}

		self.emit_op(Op::DeleteText {
			stream,
			start_id: marker_id,
			clock_len: 1,
		});
		self.set_deleted(new_block, true, Track::Untracked);
		self.note_stream_change(stream);
		self.note_node_change(new_block);

		UndoAction::JoinedSplit {
			stream,
			block_id: new_block,
			parent,
			kind,
			split_offset: live_offset,
		}
	}

	fn undo_joined_split(
		&mut self,
		stream: NodeId,
		block_id: NodeId,
		parent: NodeId,
		kind: u16,
		split_offset: usize,
	) -> Option<UndoAction> {
		let clamped = {
			let text_stream = self.streams.get(&stream)?;
			split_offset.min(text_stream.live_len())
		};
		let jitter = self.next_jitter();
		let new_key = self.tree.key_after(parent, stream, jitter);
		let marker_op = self.alloc_clock(1);
		let stamp = self.tick_lamport();
		let outcome = self
			.streams
			.get_mut(&stream)?
			.local_insert_split(clamped, marker_op, block_id);
		let marker_wire = self.peers.to_wire(marker_op);

		self.tree.rebind_split_node(
			block_id,
			kind,
			parent,
			new_key.clone(),
			stamp,
			stream,
			marker_wire,
		);
		self.emit_op(Op::SplitBlock {
			stream,
			marker_id: marker_wire,
			origin_left: self.peers.to_wire(outcome.origin_left),
			origin_right: self.peers.to_wire(outcome.origin_right),
			new_block: block_id,
			kind,
			parent,
			key: new_key,
			stamp,
		});
		self.note_stream_change(stream);
		self.note_node_change(block_id);

		Some(UndoAction::SplitBlock {
			stream,
			marker_id: marker_wire,
			new_block: block_id,
			parent,
			kind,
			split_offset: clamped,
		})
	}

	#[allow(clippy::too_many_arguments)]
	fn undo_applied_mark(
		&mut self,
		stream: NodeId,
		kind: u16,
		attrs: Value,
		start: WireAnchor,
		end: WireAnchor,
		expand: Expand,
		allow_overlap: bool,
		active: bool,
	) -> Option<UndoAction> {
		let mark_op = self.alloc_clock(1);
		let lamport = self.tick_lamport().lamport;
		let inverted = !active;
		let s_anchor = Anchor::new(self.peers.from_wire(start.op_id), start.bias);
		let e_anchor = Anchor::new(self.peers.from_wire(end.op_id), end.bias);

		{
			let text_stream = self.streams.get_mut(&stream)?;
			text_stream.apply_mark(
				MarkSpan {
					id: mark_op,
					lamport,
					kind,
					attrs: attrs.clone(),
					start: s_anchor,
					end: e_anchor,
					expand,
					allow_overlap,
					active: inverted,
				},
				&self.peers,
			);
		}

		self.emit_op(Op::ApplyMark {
			stream,
			mark_id: self.peers.to_wire(mark_op),
			lamport,
			kind,
			attrs: attrs.clone(),
			start,
			end,
			expand,
			allow_overlap,
			active: inverted,
		});
		self.note_stream_change(stream);

		Some(UndoAction::AppliedMark {
			stream,
			kind,
			attrs,
			start,
			end,
			expand,
			allow_overlap,
			active: inverted,
		})
	}

	fn note_node_change(&mut self, node_id: NodeId) {
		if self.track_changes {
			self.changes.nodes.push(node_id);
		}
	}

	fn note_prop_change(&mut self, node_id: NodeId, key: PropKey) {
		if self.track_changes {
			self.changes.props.push((node_id, key));
		}
	}

	fn note_stream_change(&mut self, stream: NodeId) {
		if self.track_changes {
			self.changes.streams.push(stream);
		}
	}

	/// Merge a full columnar snapshot (`CVSN`) into this document via CRDT joins.
	pub(crate) fn merge_snapshot_bytes(&mut self, bytes: &[u8]) -> Result<ApplySummary> {
		let incoming = codec::snapshot::decode_snapshot(self.local_peer, bytes, self.limits)?;
		self.epoch = self.epoch.max(incoming.epoch);
		self.lamport = self.lamport.max(incoming.lamport);

		if self.tree.node_count() == 0 && self.streams.is_empty() {
			return Ok(self.adopt_snapshot_directly(incoming));
		}

		self.merge_peer_frontiers(&incoming);
		let mut changed = self.merge_tree_nodes(incoming.tree.nodes);

		for (stream_id, inc_stream) in incoming.streams {
			changed |= self.merge_single_stream(stream_id, &inc_stream, &incoming.peers);
		}

		if changed && self.track_changes {
			self.changes.full_sync = true;
		}

		Ok(ApplySummary {
			applied_ops: usize::from(changed),
			pending_ops: self.pending.len(),
			changed,
		})
	}

	fn adopt_snapshot_directly(&mut self, incoming: Self) -> ApplySummary {
		self.peers = incoming.peers;
		self.local_idx = self.peers.intern(self.local_peer);
		self.frontier = incoming.frontier;
		self.next_clock = self.frontier.clock(self.local_idx).saturating_add(1);
		self.next_node_seq = incoming.next_node_seq;
		self.tree = incoming.tree;
		self.streams = incoming.streams;
		self.recent_log_truncated = true;

		let count = self.tree.node_count();

		if count > 0 && self.track_changes {
			self.changes.full_sync = true;
		}

		ApplySummary {
			applied_ops: count,
			pending_ops: self.pending.len(),
			changed: count > 0,
		}
	}

	fn merge_peer_frontiers(&mut self, incoming: &Self) {
		for &peer_id in incoming.peers.as_slice() {
			let local_idx = self.peers.intern(peer_id);

			if let Some(inc_idx) = incoming.peers.get_index(peer_id) {
				let inc_clock = incoming.frontier.clock(inc_idx);
				self.frontier.observe(local_idx, inc_clock);
			}
		}

		self.next_clock = self
			.next_clock
			.max(self.frontier.clock(self.local_idx).saturating_add(1));
	}

	fn merge_tree_nodes(&mut self, nodes: rustc_hash::FxHashMap<NodeId, TreeNode>) -> bool {
		let mut changed = false;

		for (node_id, node) in nodes {
			changed |= self.merge_one_tree_node(node_id, node);
		}

		changed
	}

	fn merge_one_tree_node(&mut self, node_id: NodeId, node: TreeNode) -> bool {
		let mut changed = self.tree.insert_node(
			node_id,
			node.kind.value,
			node.parent,
			node.key,
			node.pos_stamp,
			node.stream,
			node.slice_start,
		);
		changed |= self
			.tree
			.set_kind(node_id, node.kind.value, node.kind.stamp);
		changed |= self
			.tree
			.set_deleted(node_id, node.deleted.value, node.deleted.stamp);

		for (slot, reg) in node.fast_props {
			changed |= self
				.tree
				.set_prop(node_id, PropKey::Slot(slot), reg.value, reg.stamp);
		}

		for (name, reg) in node.named_props {
			changed |= self
				.tree
				.set_prop(node_id, PropKey::Name(name), reg.value, reg.stamp);
		}

		changed
	}

	fn merge_single_stream(
		&mut self,
		stream_id: NodeId,
		inc_stream: &TextStream,
		inc_peers: &PeerTable,
	) -> bool {
		let mut changed = false;

		for run in inc_stream.iter_runs() {
			changed |= self.merge_stream_run(stream_id, inc_stream, inc_peers, run);
		}

		for mark in inc_stream.marks() {
			changed |= self.merge_stream_mark(stream_id, inc_peers, mark);
		}

		changed
	}

	fn merge_stream_run(
		&mut self,
		stream_id: NodeId,
		inc_stream: &TextStream,
		inc_peers: &PeerTable,
		run: &text::Run,
	) -> bool {
		let op_id = self.peers.from_wire(inc_peers.to_wire(run.op_id));
		let origin_left = self.peers.from_wire(inc_peers.to_wire(run.origin_left));
		let origin_right = self.peers.from_wire(inc_peers.to_wire(run.origin_right));

		let target_stream = self
			.streams
			.entry(stream_id)
			.or_insert_with(|| TextStream::new(stream_id));

		let mapped_kind = map_run_kind(run, inc_stream, target_stream);
		let mapped = text::Run {
			op_id,
			origin_left,
			origin_right,
			deleted: run.deleted,
			kind: mapped_kind,
		};

		target_stream.integrate_run(mapped, &self.peers)
			|| (run.deleted && target_stream.delete_range_by_id(op_id, run.clock_len()))
	}

	fn merge_stream_mark(
		&mut self,
		stream_id: NodeId,
		inc_peers: &PeerTable,
		mark: &MarkSpan,
	) -> bool {
		let mapped_mark = MarkSpan {
			id: self.peers.from_wire(inc_peers.to_wire(mark.id)),
			lamport: mark.lamport,
			kind: mark.kind,
			attrs: mark.attrs.clone(),
			start: Anchor::new(
				self.peers.from_wire(inc_peers.to_wire(mark.start.op_id)),
				mark.start.bias,
			),
			end: Anchor::new(
				self.peers.from_wire(inc_peers.to_wire(mark.end.op_id)),
				mark.end.bias,
			),
			expand: mark.expand,
			allow_overlap: mark.allow_overlap,
			active: mark.active,
		};

		let target_stream = self
			.streams
			.entry(stream_id)
			.or_insert_with(|| TextStream::new(stream_id));

		target_stream.apply_mark(mapped_mark, &self.peers)
	}

	/// Check whether every causal dependency of `operation` is already present locally.
	pub(crate) fn is_op_ready(&self, operation: &Op) -> bool {
		match operation {
			Op::InsertText {
				stream,
				origin_left,
				origin_right,
				..
			}
			| Op::InsertEmbed {
				stream,
				origin_left,
				origin_right,
				..
			}
			| Op::SplitBlock {
				stream,
				origin_left,
				origin_right,
				..
			} => {
				self.stream_has_wire_op(*stream, *origin_left)
					&& self.stream_has_wire_op(*stream, *origin_right)
			}
			Op::DeleteText {
				stream,
				start_id,
				clock_len,
			} => {
				let end_id = WireOpId::new(
					start_id.peer,
					start_id.clock.saturating_add(clock_len.saturating_sub(1)),
				);

				self.stream_has_wire_op(*stream, *start_id)
					&& self.stream_has_wire_op(*stream, end_id)
			}
			Op::ApplyMark {
				stream, start, end, ..
			} => {
				self.stream_has_wire_op(*stream, start.op_id)
					&& self.stream_has_wire_op(*stream, end.op_id)
			}
			Op::MoveNode {
				node_id, parent, ..
			} => {
				self.tree.nodes.contains_key(node_id)
					&& (parent.is_root() || self.tree.nodes.contains_key(parent))
			}
			Op::SetDeleted { node_id, .. }
			| Op::SetKind { node_id, .. }
			| Op::SetProp { node_id, .. } => self.tree.nodes.contains_key(node_id),
			Op::InsertNode { .. } => true,
		}
	}

	fn stream_has_wire_op(&self, stream_id: NodeId, wire: WireOpId) -> bool {
		let Some(stream) = self.streams.get(&stream_id) else {
			return false;
		};

		if wire.is_root() {
			return true;
		}

		let Some(idx) = self.peers.get_index(wire.peer) else {
			return false;
		};

		stream.contains_op(OpId::new(idx, wire.clock))
	}

	/// Integrate `operation` immediately if causally ready, else buffer in [`PendingQueue`].
	pub(crate) fn try_apply_remote_op(
		&mut self,
		operation: Op,
		summary: &mut ApplySummary,
	) -> bool {
		if !self.is_op_ready(&operation) {
			let _ = self.pending.push(operation);

			return false;
		}

		self.lamport = self.lamport.max(operation.lamport());
		self.record_recent_op(&operation);

		let changed = self.integrate_ready_op(operation);
		summary.applied_ops += 1;
		summary.changed |= changed;

		true
	}

	fn record_recent_op(&mut self, operation: &Op) {
		if self.recent_log_truncated {
			return;
		}

		if self.recent_log.len() >= RECENT_OP_LOG_CAP {
			self.recent_log.clear();
			self.recent_log_truncated = true;
		} else {
			self.recent_log.push(operation.clone());
		}
	}

	/// Repeatedly drain newly unblocked operations from [`PendingQueue`] until fixpoint.
	pub(crate) fn drain_pending(&mut self, summary: &mut ApplySummary) {
		if self.pending.is_empty() {
			return;
		}

		let mut queued = self.pending.drain_all();
		let mut remaining = Vec::with_capacity(queued.len());

		while !queued.is_empty() {
			let mut progressed = false;

			for operation in queued.drain(..) {
				if self.is_op_ready(&operation) {
					progressed |= self.try_apply_remote_op(operation, summary);
				} else {
					remaining.push(operation);
				}
			}

			if !progressed {
				for operation in remaining {
					let _ = self.pending.push(operation);
				}

				return;
			}

			std::mem::swap(&mut queued, &mut remaining);
		}
	}

	fn integrate_ready_op(&mut self, operation: Op) -> bool {
		match operation {
			Op::InsertNode {
				node_id,
				kind,
				parent,
				key,
				stamp,
				initial_text,
				slice_binding,
			} => {
				self.apply_insert_node(
					node_id,
					kind,
					parent,
					key,
					stamp,
					initial_text,
					slice_binding,
				)
			}
			Op::MoveNode {
				node_id,
				parent,
				key,
				stamp,
			} => {
				let affected = self.track_changes.then_some(&mut self.changes.nodes);
				self.tree
					.apply_move_recording(node_id, parent, key, stamp, affected)
			}
			Op::SetDeleted {
				node_id,
				deleted,
				stamp,
			} => {
				let changed = self.tree.set_deleted(node_id, deleted, stamp);

				if changed {
					self.note_node_change(node_id);
				}

				changed
			}
			Op::SetKind {
				node_id,
				kind,
				stamp,
			} => {
				let changed = self.tree.set_kind(node_id, kind, stamp);

				if changed {
					self.note_node_change(node_id);
				}

				changed
			}
			Op::SetProp {
				node_id,
				key,
				value,
				stamp,
			} => {
				let changed = self.tree.set_prop(node_id, key.clone(), value, stamp);

				if changed {
					self.note_prop_change(node_id, key);
				}

				changed
			}
			Op::InsertText {
				stream,
				op_id,
				origin_left,
				origin_right,
				text,
			} => self.apply_insert_text(stream, op_id, origin_left, origin_right, text),
			Op::InsertEmbed {
				stream,
				op_id,
				origin_left,
				origin_right,
				kind,
				attrs,
			} => self.apply_insert_embed(stream, op_id, origin_left, origin_right, kind, attrs),
			Op::SplitBlock {
				stream,
				marker_id,
				origin_left,
				origin_right,
				new_block,
				kind,
				parent,
				key,
				stamp,
			} => {
				self.apply_split_block(
					stream,
					marker_id,
					origin_left,
					origin_right,
					new_block,
					kind,
					parent,
					key,
					stamp,
				)
			}
			Op::DeleteText {
				stream,
				start_id,
				clock_len,
			} => self.apply_delete_text(stream, start_id, clock_len),
			Op::ApplyMark {
				stream,
				mark_id,
				lamport,
				kind,
				attrs,
				start,
				end,
				expand,
				allow_overlap,
				active,
			} => {
				self.apply_remote_mark(
					stream,
					(mark_id, lamport),
					kind,
					attrs,
					start,
					end,
					expand,
					allow_overlap,
					active,
				)
			}
		}
	}

	#[allow(clippy::too_many_arguments)]
	fn apply_insert_node(
		&mut self,
		node_id: NodeId,
		kind: u16,
		parent: NodeId,
		key: FracKey,
		stamp: LamportStamp,
		initial_text: Option<(WireOpId, String)>,
		slice_binding: Option<(NodeId, WireOpId)>,
	) -> bool {
		self.observe_node_seq(node_id);
		let mut changed = false;

		let (stream_ref, slice_ref) = if let Some((wire_op, text)) = initial_text {
			changed |= self.seed_initial_stream_text(node_id, wire_op, &text);

			(Some(node_id), None)
		} else if let Some((stream_id, marker)) = slice_binding {
			(Some(stream_id), Some(marker))
		} else {
			(None, None)
		};

		let affected = self.track_changes.then_some(&mut self.changes.nodes);
		changed |= self.tree.insert_node_recording(
			node_id, kind, parent, key, stamp, stream_ref, slice_ref, affected,
		);

		if changed {
			self.note_node_change(node_id);

			if let Some(stream_id) = stream_ref {
				self.note_stream_change(stream_id);
			}
		}

		changed
	}

	fn seed_initial_stream_text(&mut self, node_id: NodeId, wire_op: WireOpId, text: &str) -> bool {
		let op_id = self.peers.from_wire(wire_op);
		let span = text.len().max(1) as u32;
		self.frontier
			.observe(op_id.peer, op_id.clock.saturating_add(span - 1));

		let stream = self
			.streams
			.entry(node_id)
			.or_insert_with(|| TextStream::new(node_id));

		if text.is_empty() {
			return false;
		}

		let (buf_offset, byte_len) = stream.push_text_bytes(text);
		let run = text::Run {
			op_id,
			origin_left: OpId::ROOT,
			origin_right: OpId::ROOT,
			deleted: false,
			kind: text::RunKind::Text {
				buf_offset,
				byte_len,
			},
		};

		stream.integrate_run(run, &self.peers)
	}

	fn apply_insert_text(
		&mut self,
		stream: NodeId,
		op_id: WireOpId,
		origin_left: WireOpId,
		origin_right: WireOpId,
		text: String,
	) -> bool {
		let internal_id = self.peers.from_wire(op_id);
		let left = self.peers.from_wire(origin_left);
		let right = self.peers.from_wire(origin_right);
		let span = text.len().max(1) as u32;
		self.frontier
			.observe(internal_id.peer, internal_id.clock.saturating_add(span - 1));

		let Some(text_stream) = self.streams.get_mut(&stream) else {
			return false;
		};

		let fast_event =
			self.track_changes && !text_stream.has_split_markers() && text_stream.mark_count() == 0;
		let (buf_offset, byte_len) = text_stream.push_text_bytes(&text);
		let run = text::Run {
			op_id: internal_id,
			origin_left: left,
			origin_right: right,
			deleted: false,
			kind: text::RunKind::Text {
				buf_offset,
				byte_len,
			},
		};

		let Some(offset) = text_stream.integrate_run_at_offset(run, &self.peers, fast_event) else {
			return false;
		};

		if fast_event {
			self.changes.text_inserts.push(crate::TextInsertEvent {
				stream,
				offset,
				text,
			});
		} else {
			self.note_stream_change(stream);
		}

		true
	}

	fn apply_insert_embed(
		&mut self,
		stream: NodeId,
		op_id: WireOpId,
		origin_left: WireOpId,
		origin_right: WireOpId,
		kind: u16,
		attrs: Value,
	) -> bool {
		let internal_id = self.peers.from_wire(op_id);
		let left = self.peers.from_wire(origin_left);
		let right = self.peers.from_wire(origin_right);
		self.frontier.observe(internal_id.peer, internal_id.clock);

		let Some(text_stream) = self.streams.get_mut(&stream) else {
			return false;
		};

		let run = text::Run {
			op_id: internal_id,
			origin_left: left,
			origin_right: right,
			deleted: false,
			kind: text::RunKind::Embed {
				kind,
				attrs: Box::new(attrs),
			},
		};
		let changed = text_stream.integrate_run(run, &self.peers);

		if changed {
			self.note_stream_change(stream);
		}

		changed
	}

	#[allow(clippy::too_many_arguments)]
	fn apply_split_block(
		&mut self,
		stream: NodeId,
		marker_id: WireOpId,
		origin_left: WireOpId,
		origin_right: WireOpId,
		new_block: NodeId,
		kind: u16,
		parent: NodeId,
		key: FracKey,
		stamp: LamportStamp,
	) -> bool {
		self.observe_node_seq(new_block);
		let internal_marker = self.peers.from_wire(marker_id);
		let left = self.peers.from_wire(origin_left);
		let right = self.peers.from_wire(origin_right);
		self.frontier
			.observe(internal_marker.peer, internal_marker.clock);

		let mut changed = false;

		if let Some(text_stream) = self.streams.get_mut(&stream) {
			let run = text::Run {
				op_id: internal_marker,
				origin_left: left,
				origin_right: right,
				deleted: false,
				kind: text::RunKind::SplitMarker {
					next_block: new_block,
				},
			};
			changed |= text_stream.integrate_run(run, &self.peers);
		}

		changed |= self
			.tree
			.rebind_split_node(new_block, kind, parent, key, stamp, stream, marker_id);

		if changed {
			self.note_stream_change(stream);
			self.note_node_change(new_block);
		}

		changed
	}

	fn apply_delete_text(&mut self, stream: NodeId, start_id: WireOpId, clock_len: u32) -> bool {
		let internal_start = self.peers.from_wire(start_id);
		let Some(text_stream) = self.streams.get_mut(&stream) else {
			return false;
		};

		let changed = text_stream.delete_range_by_id(internal_start, clock_len);

		if changed {
			self.note_stream_change(stream);
		}

		changed
	}

	#[allow(clippy::too_many_arguments)]
	fn apply_remote_mark(
		&mut self,
		stream: NodeId,
		(mark_id, lamport): (WireOpId, u64),
		kind: u16,
		attrs: Value,
		start: WireAnchor,
		end: WireAnchor,
		expand: Expand,
		allow_overlap: bool,
		active: bool,
	) -> bool {
		let internal_mark = self.peers.from_wire(mark_id);
		let start_op = self.peers.from_wire(start.op_id);
		let end_op = self.peers.from_wire(end.op_id);
		self.frontier
			.observe(internal_mark.peer, internal_mark.clock);

		let Some(text_stream) = self.streams.get_mut(&stream) else {
			return false;
		};

		let changed = text_stream.apply_mark(
			MarkSpan {
				id: internal_mark,
				lamport,
				kind,
				attrs,
				start: Anchor::new(start_op, start.bias),
				end: Anchor::new(end_op, end.bias),
				expand,
				allow_overlap,
				active,
			},
			&self.peers,
		);

		if changed {
			self.note_stream_change(stream);
		}

		changed
	}
}

fn map_run_kind(
	run: &text::Run,
	inc_stream: &TextStream,
	target_stream: &mut TextStream,
) -> text::RunKind {
	match &run.kind {
		text::RunKind::Text { byte_len, .. } if run.deleted => {
			text::RunKind::Text {
				buf_offset: 0,
				byte_len: *byte_len,
			}
		}
		text::RunKind::Text { .. } => {
			let text = inc_stream.run_str(run);
			let (buf_offset, byte_len) = target_stream.push_text_bytes(text);

			text::RunKind::Text {
				buf_offset,
				byte_len,
			}
		}
		text::RunKind::Embed { kind, attrs } => {
			text::RunKind::Embed {
				kind: *kind,
				attrs: attrs.clone(),
			}
		}
		text::RunKind::SplitMarker { next_block } => {
			text::RunKind::SplitMarker {
				next_block: *next_block,
			}
		}
	}
}
