//! Who else is editing, and where their carets are.
//!
//! Presence rides on [`canvist_crdt::Awareness`], which tracks only peers whose
//! state changed since the last broadcast (`O(changed_peers)` instead of
//! re-encoding every connected peer). Carets are UTF-8 native
//! [`WireAnchor`](canvist_crdt::WireAnchor)s inside a block's
//! [`TextStream`](canvist_crdt::TextStream), so they stay attached to their
//! characters while collaborators type or even split blocks.

use canvist_crdt::Awareness;
use canvist_crdt::AwarenessDelta;
use canvist_crdt::Bias;
use canvist_crdt::DecodeLimits;
use canvist_crdt::NodeId as CrdtNodeId;
use canvist_crdt::PeerId;
use canvist_crdt::Value as CrdtValue;
use canvist_crdt::WireAnchor;
use canvist_crdt::WireOpId;
use canvist_model::Document;
use canvist_model::Point;
use canvist_model::Selection;

use crate::Binding;
use crate::CollabError;

/// How a collaborator appears to others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
	/// The display name.
	pub name: String,
	/// A CSS color for their caret and selection, such as `#f97316`.
	pub color: String,
}

/// Another peer currently connected to the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Collaborator {
	/// Their awareness client id.
	pub client_id: u64,
	/// Who they are, if they said.
	pub user: Option<User>,
	/// Their selection in this peer's document, if it is a text selection in
	/// blocks this peer shows.
	pub selection: Option<Selection>,
}

/// This peer's presence state and everyone else's.
#[derive(Clone, Debug)]
pub struct Presence {
	awareness: Awareness,
}

impl Presence {
	/// Presence for `binding`'s shared document.
	pub fn new(binding: &Binding) -> Self {
		Self {
			awareness: Awareness::new(binding.crdt().local_peer()),
		}
	}

	/// Presence for a standalone peer id (e.g. for a canvas scene or server).
	pub fn with_client_id(client_id: u64) -> Result<Self, CollabError> {
		let peer = PeerId::new(client_id)?;

		Ok(Self {
			awareness: Awareness::new(peer),
		})
	}

	/// This peer's awareness client id.
	pub const fn client_id(&self) -> u64 {
		self.awareness.local_peer().get()
	}

	/// Number of currently active peers (including this peer if published).
	pub fn active_count(&self) -> usize {
		self.awareness.active_count()
	}

	/// Publish who this peer is and where its selection is in `doc`.
	pub fn set_local(
		&mut self,
		(binding, doc): (&Binding, &Document),
		user: &User,
		selection: Option<Selection>,
	) {
		let cursor = selection.and_then(|sel| encode_selection(binding, doc, sel));
		// Keys are emitted in strict alphabetical order: "color", ["cursor"], "name".
		let mut root = Vec::with_capacity(if cursor.is_some() { 3 } else { 2 });
		root.push(("color".to_owned(), CrdtValue::Str(user.color.clone())));

		if let Some(cursor) = cursor {
			root.push(("cursor".to_owned(), cursor));
		}

		root.push(("name".to_owned(), CrdtValue::Str(user.name.clone())));

		self.awareness.set_local(Some(CrdtValue::Map(root)));
	}

	/// Withdraw this peer's state, as when leaving the document.
	pub fn clear_local(&mut self) {
		self.awareness.set_local(None);
	}

	/// Every other connected peer, with selections resolved against `doc`.
	pub fn collaborators(&self, binding: &Binding, doc: &Document) -> Vec<Collaborator> {
		let mut collaborators: Vec<Collaborator> = self
			.awareness
			.remotes()
			.map(|(peer, value)| {
				Collaborator {
					client_id: peer.get(),
					user: decode_user(value),
					selection: decode_selection(binding, doc, value),
				}
			})
			.collect();
		canvist_crdt::sort::sort_unstable_by_key(&mut collaborators, |collaborator| {
			collaborator.client_id
		});

		collaborators
	}

	/// Every active peer's presence state encoded as binary bytes, for a newly
	/// connected peer.
	pub fn encode(&self) -> Vec<u8> {
		self.awareness.full_delta().encode()
	}

	/// Only peers whose state changed since the last call (`O(changed_peers)`).
	pub fn take_local_change(&mut self) -> Option<AwarenessDelta> {
		let delta = self.awareness.take_dirty_delta();

		(!delta.is_empty()).then_some(delta)
	}

	/// Merge another peer's binary-encoded awareness delta.
	pub fn apply(&mut self, update: &[u8]) -> Result<(), CollabError> {
		let delta = AwarenessDelta::decode(update, DecodeLimits::default())?;
		self.apply_delta(&delta);

		Ok(())
	}

	/// Apply an already-decoded [`AwarenessDelta`].
	pub fn apply_delta(&mut self, delta: &AwarenessDelta) {
		let _ = self.awareness.apply_delta(delta);
	}

	/// Full snapshot delta of all active peers (used when answering a query).
	pub fn full_delta(&self) -> AwarenessDelta {
		self.awareness.full_delta()
	}
}

fn encode_selection(binding: &Binding, doc: &Document, selection: Selection) -> Option<CrdtValue> {
	let Selection::Text { anchor, head } = selection else {
		return None;
	};
	let anchor_val = encode_point(binding, doc, anchor)?;
	let head_val = encode_point(binding, doc, head)?;

	Some(CrdtValue::List(vec![anchor_val, head_val]))
}

fn encode_point(binding: &Binding, doc: &Document, point: Point) -> Option<CrdtValue> {
	doc.inline(point.block)?.check_offset(point.offset).ok()?;
	let crdt_id = binding.mirror().blocks().crdt_of(point.block)?;
	let (stream_id, wire) =
		binding
			.crdt()
			.relative_anchor(crdt_id, point.offset as usize, Bias::Left)?;
	let bias_int = i64::from(match wire.bias {
		Bias::Left => 0u8,
		Bias::Right => 1u8,
	});

	Some(CrdtValue::List(vec![
		CrdtValue::Int(crdt_id.peer.get() as i64),
		CrdtValue::Int(i64::from(crdt_id.seq)),
		CrdtValue::Int(stream_id.peer.get() as i64),
		CrdtValue::Int(i64::from(stream_id.seq)),
		CrdtValue::Int(wire.op_id.peer.get() as i64),
		CrdtValue::Int(i64::from(wire.op_id.clock)),
		CrdtValue::Int(bias_int),
	]))
}

fn decode_user(value: &CrdtValue) -> Option<User> {
	let CrdtValue::Str(name) = value.map_get("name")? else {
		return None;
	};
	let color = match value.map_get("color") {
		Some(CrdtValue::Str(text)) => text.clone(),
		_ => String::new(),
	};

	Some(User {
		name: name.clone(),
		color,
	})
}

fn decode_selection(binding: &Binding, doc: &Document, value: &CrdtValue) -> Option<Selection> {
	let CrdtValue::List(pair) = value.map_get("cursor")? else {
		return None;
	};
	let [anchor_val, head_val] = pair.as_slice() else {
		return None;
	};

	Some(Selection::text(
		decode_point(binding, doc, anchor_val)?,
		decode_point(binding, doc, head_val)?,
	))
}

fn decode_point(binding: &Binding, doc: &Document, value: &CrdtValue) -> Option<Point> {
	let CrdtValue::List(fields) = value else {
		return None;
	};
	let [
		CrdtValue::Int(block_peer),
		CrdtValue::Int(block_seq),
		CrdtValue::Int(stream_peer),
		CrdtValue::Int(stream_seq),
		CrdtValue::Int(op_peer),
		CrdtValue::Int(op_clock),
		CrdtValue::Int(bias_raw),
	] = fields.as_slice()
	else {
		return None;
	};

	let block_crdt = CrdtNodeId::new(PeerId::new(*block_peer as u64).ok()?, *block_seq as u32);
	let stream_id = CrdtNodeId::new(PeerId::new(*stream_peer as u64).ok()?, *stream_seq as u32);
	let op_id = if *op_peer == 0 && *op_clock == 0 {
		WireOpId::ROOT
	} else {
		WireOpId::new(PeerId::new(*op_peer as u64).ok()?, *op_clock as u32)
	};
	let bias = if *bias_raw == 0 {
		Bias::Left
	} else {
		Bias::Right
	};

	let abs_offset = binding
		.crdt()
		.resolve_anchor(stream_id, WireAnchor::new(op_id, bias))?;

	resolve_slice_point(binding, doc, block_crdt, stream_id, abs_offset)
}

fn resolve_slice_point(
	binding: &Binding,
	doc: &Document,
	preferred_crdt: CrdtNodeId,
	stream_id: CrdtNodeId,
	abs_offset: usize,
) -> Option<Point> {
	if let Some(point) = point_in_slice(binding, doc, preferred_crdt, stream_id, abs_offset) {
		return Some(point);
	}

	let mut found = None;
	let _ = binding
		.mirror()
		.blocks()
		.visit_stream_blocks(stream_id, |candidate, _| {
			if found.is_none() {
				found = point_in_slice(binding, doc, candidate, stream_id, abs_offset);
			}

			Ok(())
		});

	found
}

fn point_in_slice(
	binding: &Binding,
	doc: &Document,
	crdt_id: CrdtNodeId,
	stream_id: CrdtNodeId,
	abs_offset: usize,
) -> Option<Point> {
	let block_id = binding.mirror().blocks().block_of(crdt_id)?;
	let (candidate_stream, start, end) = binding.crdt().block_slice_range(crdt_id)?;

	if candidate_stream != stream_id || abs_offset < start || abs_offset > end {
		return None;
	}

	let local_offset = u32::try_from(abs_offset - start).ok()?;
	let inline = doc.inline(block_id)?;
	let clamped = local_offset.min(inline.len());

	inline.check_offset(clamped).ok()?;

	Some(Point::new(block_id, clamped))
}
