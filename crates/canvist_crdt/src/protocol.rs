//! Transport-agnostic `canvist-sync` v1 binary wire protocol and scalable
//! dirty-delta [`Awareness`] (presence).
//!
//! Unlike `y-protocols` awareness (which re-serializes every peer or requires
//! JSON cursor payloads), [`Awareness`] tracks a dirty set of modified peers so
//! each presence broadcast is `O(changed_peers)` — scaling comfortably to rooms
//! with hundreds of thousands of peers.

use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;

use crate::codec::DecodeLimits;
use crate::codec::FORMAT_VERSION;
use crate::codec::ReadResult;
use crate::codec::Reader;
use crate::codec::Writer;
use crate::error::Result;
use crate::peer::PeerId;
use crate::value::Value;

/// Magic header for `canvist-sync` frames (`"CVSY"`).
pub const SYNC_MAGIC: [u8; 4] = *b"CVSY";

const MSG_SYNC_STEP1: u8 = 1;
const MSG_SYNC_STEP2: u8 = 2;
const MSG_UPDATE: u8 = 3;
const MSG_AWARENESS: u8 = 4;
const MSG_QUERY_AWARENESS: u8 = 5;
const MSG_AUTH_TOKEN: u8 = 6;
const MSG_AUTH_OK: u8 = 7;
const MSG_AUTH_DENIED: u8 = 8;
const MSG_SYNC_STATUS: u8 = 9;
const MSG_CLOSE: u8 = 10;
const MSG_KEEPALIVE: u8 = 11;

/// One binary protocol message exchanged between peers or with a sync server.
#[derive(Clone, Debug, PartialEq)]
pub enum SyncMessage {
	/// Handshake step 1: encoded [`VersionVector`](crate::VersionVector) asking
	/// for everything the sender is missing.
	SyncStep1(Vec<u8>),
	/// Handshake step 2: encoded delta or columnar snapshot answering `SyncStep1`.
	SyncStep2(Vec<u8>),
	/// Incremental live delta frame (or merged snapshot).
	Update(Vec<u8>),
	/// Delta-encoded presence update carrying only changed/removed peers.
	Awareness(AwarenessDelta),
	/// Ask the remote side to send its current awareness snapshot.
	QueryAwareness,
	/// Authenticate a connection or multiplexed document with a bearer token.
	AuthToken(String),
	/// Server confirmed authentication with the granted scope (`"read"` or `"write"`).
	AuthOk(String),
	/// Server denied access with a human-readable reason.
	AuthDenied(String),
	/// Server acknowledgement that updates up to a version were persisted.
	SyncStatus {
		/// Whether the latest update was durably persisted.
		persisted: bool,
	},
	/// Graceful document/room closure with an optional reason.
	Close(String),
	/// Lightweight keepalive frame carrying zero payload bytes.
	Keepalive,
}

/// Optional multiplexed room envelope wrapping a [`SyncMessage`] with a document name
/// (allowing one WebSocket connection to carry many documents simultaneously).
#[derive(Clone, Debug, PartialEq)]
pub struct Envelope {
	/// Target document name (`""` for single-document sockets).
	pub document: String,
	/// Inner protocol message.
	pub message: SyncMessage,
}

/// Borrowed view of a multiplexed room envelope for zero-clone encoding.
#[derive(Clone, Copy, Debug)]
pub struct EnvelopeRef<'a> {
	/// Target document name (`""` for single-document sockets).
	pub document: &'a str,
	/// Inner protocol message.
	pub message: &'a SyncMessage,
}

/// Encode a single [`SyncMessage`] into a `canvist-sync` v1 binary frame without
/// cloning its payload.
pub fn encode_message(message: &SyncMessage) -> Vec<u8> {
	encode_envelope_ref(EnvelopeRef {
		document: "",
		message,
	})
}

/// Encode a multiplexed [`Envelope`] into a `canvist-sync` v1 binary frame.
pub fn encode_envelope(envelope: &Envelope) -> Vec<u8> {
	encode_envelope_ref(EnvelopeRef {
		document: &envelope.document,
		message: &envelope.message,
	})
}

/// Encode a borrowed [`EnvelopeRef`] into a `canvist-sync` v1 binary frame
/// with accurate initial capacity.
pub fn encode_envelope_ref(envelope: EnvelopeRef<'_>) -> Vec<u8> {
	let payload_len = sync_message_capacity(envelope.message);
	let mut writer = Writer::new(40 + envelope.document.len() + payload_len);
	writer.write_raw(&SYNC_MAGIC);
	writer.write_u8(FORMAT_VERSION);
	writer.write_str(envelope.document);
	write_sync_message(&mut writer, envelope.message);

	writer.into_vec()
}

fn sync_message_capacity(message: &SyncMessage) -> usize {
	match message {
		SyncMessage::SyncStep1(payload)
		| SyncMessage::SyncStep2(payload)
		| SyncMessage::Update(payload) => payload.len(),
		SyncMessage::Awareness(delta) => delta.entries.len() * 24,
		SyncMessage::AuthToken(text)
		| SyncMessage::AuthOk(text)
		| SyncMessage::AuthDenied(text)
		| SyncMessage::Close(text) => text.len(),
		SyncMessage::QueryAwareness | SyncMessage::SyncStatus { .. } | SyncMessage::Keepalive => 0,
	}
}

/// Decode a `canvist-sync` v1 binary frame into an [`Envelope`] with hard limits.
pub fn decode_envelope(bytes: &[u8], limits: DecodeLimits) -> Result<Envelope> {
	let mut reader = Reader::new(bytes, limits)?;
	let decoded = decode_envelope_inner(&mut reader);

	reader.finish(decoded)
}

fn decode_envelope_inner(reader: &mut Reader<'_>) -> ReadResult<Envelope> {
	reader.read_header(SYNC_MAGIC, "bad sync frame magic")?;
	let document = reader.read_str()?.to_owned();
	let message = read_sync_message(reader)?;

	if reader.remaining() != 0 {
		return Err(reader.fail_malformed("trailing bytes in sync frame"));
	}

	Ok(Envelope { document, message })
}

/// Decode a single-document `canvist-sync` v1 frame into a [`SyncMessage`].
pub fn decode_message(bytes: &[u8], limits: DecodeLimits) -> Result<SyncMessage> {
	Ok(decode_envelope(bytes, limits)?.message)
}

fn write_sync_message(writer: &mut Writer, message: &SyncMessage) {
	match message {
		SyncMessage::SyncStep1(payload) => {
			writer.write_u8(MSG_SYNC_STEP1);
			writer.write_bytes(payload);
		}
		SyncMessage::SyncStep2(payload) => {
			writer.write_u8(MSG_SYNC_STEP2);
			writer.write_bytes(payload);
		}
		SyncMessage::Update(payload) => {
			writer.write_u8(MSG_UPDATE);
			writer.write_bytes(payload);
		}
		SyncMessage::Awareness(delta) => {
			writer.write_u8(MSG_AWARENESS);
			write_awareness_delta(writer, delta);
		}
		SyncMessage::QueryAwareness => writer.write_u8(MSG_QUERY_AWARENESS),
		SyncMessage::AuthToken(token) => {
			writer.write_u8(MSG_AUTH_TOKEN);
			writer.write_str(token);
		}
		SyncMessage::AuthOk(scope) => {
			writer.write_u8(MSG_AUTH_OK);
			writer.write_str(scope);
		}
		SyncMessage::AuthDenied(reason) => {
			writer.write_u8(MSG_AUTH_DENIED);
			writer.write_str(reason);
		}
		SyncMessage::SyncStatus { persisted } => {
			writer.write_u8(MSG_SYNC_STATUS);
			writer.write_u8(u8::from(*persisted));
		}
		SyncMessage::Close(reason) => {
			writer.write_u8(MSG_CLOSE);
			writer.write_str(reason);
		}
		SyncMessage::Keepalive => writer.write_u8(MSG_KEEPALIVE),
	}
}

fn read_sync_message(reader: &mut Reader<'_>) -> ReadResult<SyncMessage> {
	match reader.read_u8()? {
		MSG_SYNC_STEP1 => Ok(SyncMessage::SyncStep1(reader.read_bytes()?.to_vec())),
		MSG_SYNC_STEP2 => Ok(SyncMessage::SyncStep2(reader.read_bytes()?.to_vec())),
		MSG_UPDATE => Ok(SyncMessage::Update(reader.read_bytes()?.to_vec())),
		MSG_AWARENESS => Ok(SyncMessage::Awareness(read_awareness_delta(reader)?)),
		MSG_QUERY_AWARENESS => Ok(SyncMessage::QueryAwareness),
		MSG_AUTH_TOKEN => Ok(SyncMessage::AuthToken(reader.read_str()?.to_owned())),
		MSG_AUTH_OK => Ok(SyncMessage::AuthOk(reader.read_str()?.to_owned())),
		MSG_AUTH_DENIED => Ok(SyncMessage::AuthDenied(reader.read_str()?.to_owned())),
		MSG_SYNC_STATUS => {
			Ok(SyncMessage::SyncStatus {
				persisted: reader.read_u8()? != 0,
			})
		}
		MSG_CLOSE => Ok(SyncMessage::Close(reader.read_str()?.to_owned())),
		MSG_KEEPALIVE => Ok(SyncMessage::Keepalive),
		tag => Err(reader.fail_tag(tag)),
	}
}

/// Ephemeral presence state for one peer (user identity, selection anchors, typing status).
#[derive(Clone, Debug, PartialEq)]
pub struct PeerPresence {
	/// Monotonic per-peer presence clock (higher clock wins).
	pub clock: u32,
	/// Presence payload (`None` indicates peer disconnected / cleared state).
	pub state: Option<Value>,
}

/// Delta carrying only peers whose presence changed since the previous broadcast.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AwarenessDelta {
	/// Updated or removed peer entries `(peer_id, clock, state)`.
	pub entries: Vec<(PeerId, PeerPresence)>,
}

impl AwarenessDelta {
	/// Whether this delta contains no updates.
	pub fn is_empty(&self) -> bool {
		self.entries.is_empty()
	}

	/// Encode this awareness delta directly to bytes.
	pub fn encode(&self) -> Vec<u8> {
		let mut writer = Writer::new(16 + self.entries.len() * 24);
		write_awareness_delta(&mut writer, self);

		writer.into_vec()
	}

	/// Decode an awareness delta with [`DecodeLimits`].
	pub fn decode(bytes: &[u8], limits: DecodeLimits) -> Result<Self> {
		let mut reader = Reader::new(bytes, limits)?;
		let decoded = read_awareness_delta(&mut reader);

		reader.finish(decoded)
	}
}

/// Exact wire byte size of a single-entry [`AwarenessDelta`] for `(peer_id, presence)`
/// without allocating or cloning the presence payload.
pub fn encoded_presence_size(peer_id: PeerId, presence: &PeerPresence) -> usize {
	let entry_bytes = crate::codec::var_u64_len(peer_id.get())
		+ crate::codec::var_u64_len(u64::from(presence.clock))
		+ 1
		+ presence
			.state
			.as_ref()
			.map_or(0, crate::codec::encoded_value_size);

	// 1 byte for the entry-count varint (`1`).
	1 + entry_bytes
}

fn write_awareness_delta(writer: &mut Writer, delta: &AwarenessDelta) {
	writer.write_var_usize(delta.entries.len());

	for (peer_id, presence) in &delta.entries {
		writer.write_var_u64(peer_id.get());
		writer.write_var_u32(presence.clock);

		match &presence.state {
			Some(value) => {
				writer.write_u8(1);
				writer.write_value(value);
			}
			None => writer.write_u8(0),
		}
	}
}

fn read_awareness_delta(reader: &mut Reader<'_>) -> ReadResult<AwarenessDelta> {
	let count = reader.read_var_usize()?;
	reader.check_limit("awareness_entries", count, reader.limits().max_peers)?;

	let mut entries = Vec::with_capacity(count.min(reader.remaining()));

	for _ in 0..count {
		let raw_peer = reader.read_var_u64()?;
		let peer_id = reader.check_result(PeerId::new(raw_peer))?;
		let clock = reader.read_var_u32()?;
		let present = reader.read_u8()? != 0;
		let state = if present {
			Some(reader.read_value()?)
		} else {
			None
		};
		entries.push((peer_id, PeerPresence { clock, state }));
	}

	Ok(AwarenessDelta { entries })
}

/// Scalable presence table supporting dirty-delta broadcasts (`O(changed_peers)`).
#[derive(Clone, Debug)]
pub struct Awareness {
	local_peer: PeerId,
	states: FxHashMap<PeerId, PeerPresence>,
	dirty: FxHashSet<PeerId>,
}

impl Awareness {
	/// Create a presence table owned by `local_peer`.
	pub fn new(local_peer: PeerId) -> Self {
		Self {
			local_peer,
			states: FxHashMap::default(),
			dirty: FxHashSet::default(),
		}
	}

	/// This peer's id.
	pub const fn local_peer(&self) -> PeerId {
		self.local_peer
	}

	/// Number of currently active (non-removed) peers in the room.
	pub fn active_count(&self) -> usize {
		self.states
			.values()
			.filter(|entry| entry.state.is_some())
			.count()
	}

	/// Publish or clear (`None`) this peer's local presence state.
	pub fn set_local(&mut self, state: Option<Value>) {
		let next_clock = self
			.states
			.get(&self.local_peer)
			.map_or(1, |entry| entry.clock.saturating_add(1));

		self.states.insert(
			self.local_peer,
			PeerPresence {
				clock: next_clock,
				state,
			},
		);
		self.dirty.insert(self.local_peer);
	}

	/// Apply an incoming [`AwarenessDelta`], returning the peers whose state
	/// actually advanced (for selective server fan-out).
	pub fn apply_delta(&mut self, delta: &AwarenessDelta) -> Vec<PeerId> {
		let mut updated = Vec::new();

		for (peer_id, incoming) in &delta.entries {
			let should_apply = match self.states.get(peer_id) {
				None => true,
				Some(existing) => incoming.clock > existing.clock,
			};

			if should_apply {
				self.states.insert(*peer_id, incoming.clone());
				updated.push(*peer_id);
			}
		}

		updated
	}

	/// Drain only the peers modified since the last call (`O(changed_peers)`).
	pub fn take_dirty_delta(&mut self) -> AwarenessDelta {
		let mut entries = Vec::with_capacity(self.dirty.len());

		for peer_id in self.dirty.drain() {
			if let Some(entry) = self.states.get(&peer_id) {
				entries.push((peer_id, entry.clone()));
			}
		}

		crate::sort::sort_unstable_by_key(&mut entries, |(peer_id, _)| *peer_id);

		AwarenessDelta { entries }
	}

	/// Encode the full snapshot of all active peers (used when answering `QueryAwareness`).
	pub fn full_delta(&self) -> AwarenessDelta {
		let mut entries: Vec<(PeerId, PeerPresence)> = self
			.states
			.iter()
			.filter(|(_, entry)| entry.state.is_some())
			.map(|(&peer_id, entry)| (peer_id, entry.clone()))
			.collect();
		crate::sort::sort_unstable_by_key(&mut entries, |(peer_id, _)| *peer_id);

		AwarenessDelta { entries }
	}

	/// Read the current presence value for `peer_id`.
	pub fn get(&self, peer_id: PeerId) -> Option<&Value> {
		self.states.get(&peer_id)?.state.as_ref()
	}

	/// Iterate over every remote peer with active presence state.
	pub fn remotes(&self) -> impl Iterator<Item = (PeerId, &Value)> + '_ {
		self.states.iter().filter_map(|(&peer_id, entry)| {
			if peer_id == self.local_peer {
				return None;
			}

			entry.state.as_ref().map(|val| (peer_id, val))
		})
	}

	/// Remove a disconnected peer (tombstoning its entry and marking it dirty).
	pub fn remove_peer(&mut self, peer_id: PeerId) -> bool {
		let Some(existing) = self.states.get_mut(&peer_id) else {
			return false;
		};

		if existing.state.is_none() {
			return false;
		}

		existing.clock = existing.clock.saturating_add(1);
		existing.state = None;
		self.dirty.insert(peer_id);

		true
	}
}
