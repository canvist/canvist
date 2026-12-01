//! One peer's session with one room, independent of the transport.
//!
//! The session reads y-protocols messages and decides what to apply,
//! broadcast, and answer. The y-websocket and Hocuspocus transports only
//! frame the bytes.

use std::sync::Arc;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use tokio::time::Instant;
use yrs::StateVector;
use yrs::encoding::read::Cursor;
use yrs::sync::Message;
use yrs::sync::MessageReader;
use yrs::sync::SyncMessage;
use yrs::updates::decoder::Decode;
use yrs::updates::decoder::DecoderV1;

use super::room::Limits;
use super::room::PeerId;
use super::room::Room;
use super::validate::Rejected;
use crate::auth::AuthError;
use crate::auth::LEEWAY_SECONDS;
use crate::auth::MAX_TOKEN_SECONDS;
use crate::auth::Principal;
use crate::auth::Scope;
use crate::names::DocumentKey;
use crate::names::DocumentName;

/// The most y-protocols messages one frame may carry. y-websocket and
/// Hocuspocus clients send one message per frame, so a correct client never
/// comes near sixteen.
const MAX_FRAME_MESSAGES: usize = 16;

/// Verified access to one document, shared by both transports.
#[derive(Debug)]
pub struct Grant {
	/// The document this grant covers.
	pub key: DocumentKey,
	/// What the peer may do.
	pub scope: Scope,
	/// The token subject for logs and webhooks.
	pub editor: Arc<str>,
	/// The monotonic deadline, including token verification's clock skew tolerance.
	pub expires_at: Option<Instant>,
}

impl Grant {
	/// Bind a verified principal to a document and its remaining token lifetime.
	pub fn new(principal: &Principal, name: DocumentName) -> Result<Self, AuthError> {
		let scope = principal.scope_for(&name).ok_or(AuthError::Forbidden)?;
		let now = SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.unwrap_or_default();
		let expires_at = principal.expires_at().map(|expiry| {
			// Minted tokens live at most a day. Bound the timer even for a
			// signed claim with an out-of-range Unix timestamp.
			let remaining = Duration::from_secs(expiry)
				.saturating_sub(now)
				.min(Duration::from_secs(MAX_TOKEN_SECONDS + LEEWAY_SECONDS));
			Instant::now() + remaining
		});

		Ok(Self {
			key: DocumentKey {
				project: principal.project.clone(),
				environment: principal.environment.clone(),
				name,
			},
			scope,
			editor: Arc::from(principal.subject()),
			expires_at,
		})
	}

	/// Whether the token's lifetime has ended.
	pub fn is_expired(&self) -> bool {
		self.expires_at
			.is_some_and(|deadline| deadline <= Instant::now())
	}
}

/// What to send back to the peer that sent a message.
#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
	/// A y-protocols message.
	Message(Vec<u8>),
	/// The room's sync step 1, answering the peer's step 1. Hocuspocus peers
	/// expect it; y-websocket peers already got it on connect.
	Step1(Vec<u8>),
	/// Whether an update was accepted. Hocuspocus peers use it to track
	/// unsaved changes; y-websocket has no such message.
	SyncStatus(bool),
}

/// A message the session could not read.
#[derive(Debug, thiserror::Error)]
#[error("malformed y-protocols message")]
pub struct Malformed;

/// The replies to one frame, and what the frame has been answered already.
#[derive(Default)]
struct Replies {
	messages: Vec<Reply>,
	/// The y-protocols bytes the replies hold.
	bytes: usize,
	/// Whether the frame has been answered with the document and with
	/// everyone's presence. Asked again, both would repeat the same bytes.
	step1_answered: bool,
	awareness_answered: bool,
}

impl Replies {
	/// Keep `reply`, counting the y-protocols bytes it holds.
	fn push(&mut self, reply: Reply) {
		self.bytes += reply_bytes(&reply);
		self.messages.push(reply);
	}
}

/// A peer's session with a room.
#[derive(Debug)]
pub struct Session {
	room: Arc<Room>,
	peer: PeerId,
	grant: Grant,
	limits: Limits,
}

impl Session {
	/// A session for `peer` in `room`.
	pub fn new(room: Arc<Room>, peer: PeerId, grant: Grant, limits: Limits) -> Self {
		Self {
			room,
			peer,
			grant,
			limits,
		}
	}

	/// The room.
	pub fn room(&self) -> &Arc<Room> {
		&self.room
	}

	/// The peer's id in the room.
	pub fn peer(&self) -> PeerId {
		self.peer
	}

	/// The peer's current authorization.
	pub fn grant(&self) -> &Grant {
		&self.grant
	}

	/// Replace authorization without changing the room bound to this address.
	pub fn reauthorize(&mut self, grant: Grant) -> Result<(), AuthError> {
		if grant.key != self.grant.key {
			return Err(AuthError::Forbidden);
		}

		self.grant = grant;
		Ok(())
	}

	/// What the server sends when a y-websocket peer connects: its state
	/// vector and everyone's presence.
	pub fn greeting(&self) -> Vec<Vec<u8>> {
		std::iter::once(self.room.step1())
			.chain(self.room.awareness())
			.collect()
	}

	/// Handle one frame of y-protocols messages. The frame is refused, as one
	/// that cannot be read is, when it carries more than `MAX_FRAME_MESSAGES`
	/// messages or its replies exceed `max_frame_reply_bytes`. Otherwise each
	/// message is answered in turn, a sync step 1 and an awareness query at
	/// most once.
	pub fn handle(&self, frame: &[u8]) -> Result<Vec<Reply>, Malformed> {
		self.handle_with_step1(frame, true)
	}

	/// Handle one frame of y-protocols messages, skipping encoding `Reply::Step1`
	/// when the transport does not send it.
	pub fn handle_with_step1(
		&self,
		frame: &[u8],
		include_step1: bool,
	) -> Result<Vec<Reply>, Malformed> {
		let mut decoder = DecoderV1::new(Cursor::new(frame));
		let mut replies = Replies::default();
		let max_reply_bytes = self.max_frame_reply_bytes();

		for (index, message) in MessageReader::new(&mut decoder).enumerate() {
			// Each message is applied or answered separately, so one frame
			// may not carry more than any client sends.
			if index == MAX_FRAME_MESSAGES {
				return Err(Malformed);
			}

			self.handle_message(message.map_err(|_| Malformed)?, include_step1, &mut replies);

			// Refuse the rest of the frame rather than build more replies.
			if replies.bytes > max_reply_bytes {
				return Err(Malformed);
			}
		}

		Ok(replies.messages)
	}

	fn handle_message(&self, message: Message, include_step1: bool, replies: &mut Replies) {
		match message {
			Message::Sync(SyncMessage::SyncStep1(state)) => {
				self.answer_step1(&state, include_step1, replies);
			}
			Message::Sync(SyncMessage::SyncStep2(update) | SyncMessage::Update(update)) => {
				replies.push(Reply::SyncStatus(self.apply(&update)));
			}
			Message::Awareness(update) => self.room.apply_awareness(self.peer, update),
			Message::AwarenessQuery => self.answer_awareness_query(replies),
			// Clients only send auth messages to servers that ask; custom
			// messages have no meaning here.
			Message::Auth(_) | Message::Custom(..) => {}
		}
	}

	/// Answer a sync step 1 at most once per frame; repeated queries in the
	/// same frame would only repeat the document snapshot.
	fn answer_step1(&self, state: &StateVector, include_step1: bool, replies: &mut Replies) {
		if replies.step1_answered {
			return;
		}

		replies.push(Reply::Message(self.room.step2(state)));

		if include_step1 {
			replies.push(Reply::Step1(self.room.step1()));
		}

		replies.step1_answered = true;
	}

	/// Answer an awareness query at most once per frame; repeated queries in
	/// the same frame would only repeat everyone's presence.
	fn answer_awareness_query(&self, replies: &mut Replies) {
		if replies.awareness_answered {
			return;
		}

		if let Some(snapshot) = self.room.awareness() {
			replies.push(Reply::Message(snapshot));
		}

		replies.awareness_answered = true;
	}

	/// Apply `update`, returning whether it was accepted. Refused updates
	/// are dropped, not fatal: the peer keeps its local changes and stays
	/// connected.
	fn apply(&self, update: &[u8]) -> bool {
		// Viewers answer sync step 1 like everyone else, so an answer with
		// nothing new is accepted rather than refused as an edit.
		let result = match self.grant.scope {
			Scope::Read if is_empty_update(update) => return true,
			Scope::Read => Err(Rejected::ReadOnly),
			Scope::Write => {
				self.room
					.apply(Some(self.peer), &self.grant.editor, update, self.limits)
			}
		};

		match result {
			Ok(_) => true,
			Err(rejected) => {
				tracing::info!(document = %self.room.key(), editor = %self.grant.editor, %rejected, "update refused");
				false
			}
		}
	}

	/// The most y-protocols bytes one frame may be answered with: twice the
	/// largest document a room admits. A frame is answered with one whole
	/// document at most, plus a state vector and everyone's presence, and the
	/// cap follows the document limit so that this answer always fits.
	fn max_frame_reply_bytes(&self) -> usize {
		self.limits.max_document_bytes.saturating_mul(2)
	}

	/// Leave the room.
	pub fn leave(&self) {
		self.room.leave(self.peer);
	}
}

fn is_empty_update(update: &[u8]) -> bool {
	update == yrs::Update::EMPTY_V1
		|| yrs::Update::decode_v1(update).is_ok_and(|update| update.is_empty())
}

/// The y-protocols bytes `reply` carries. A sync status carries none.
fn reply_bytes(reply: &Reply) -> usize {
	match reply {
		Reply::Message(bytes) | Reply::Step1(bytes) => bytes.len(),
		Reply::SyncStatus(_) => 0,
	}
}

#[cfg(test)]
mod tests {
	use std::collections::HashMap;
	use std::sync::Arc;

	use canvist_collab::keys;
	use yrs::Array;
	use yrs::Doc;
	use yrs::Map;
	use yrs::MapPrelim;
	use yrs::Transact;
	use yrs::block::ClientID;
	use yrs::sync::AwarenessUpdate;
	use yrs::sync::awareness::AwarenessUpdateEntry;
	use yrs::updates::encoder::Encode;

	use super::*;
	use crate::names::Environment;
	use crate::names::ProjectId;
	use crate::sync::awareness::MAX_STATE_BYTES;
	use crate::sync::protocol;

	const MAX_UPDATE_BYTES: usize = 1 << 20;
	const MAX_DOCUMENT_BYTES: usize = 16 << 20;
	const LARGE_DOCUMENT_BYTES: usize = 16 * 1024;
	const PEER_ID: PeerId = 7;
	const PRESENCE_CLIENT_ID: u64 = 99;
	const MAX_AMPLIFICATION_FACTOR: usize = 64;
	const CAPPED_DOCUMENT_BYTES: usize = 900;
	const CAPPED_PRESENCE_BYTES: usize = 1500;

	const LIMITS: Limits = Limits {
		max_update_bytes: MAX_UPDATE_BYTES,
		max_document_bytes: MAX_DOCUMENT_BYTES,
	};

	fn room() -> Arc<Room> {
		Arc::new(Room::new(DocumentKey {
			project: ProjectId::new("prj_test"),
			environment: Environment::parse("test").expect("environment"),
			name: DocumentName::parse("shared").expect("name"),
		}))
	}

	/// A session for `peer` that may do `scope`.
	fn session(room: &Arc<Room>, peer: PeerId, scope: Scope, limits: Limits) -> Session {
		Session::new(
			room.clone(),
			peer,
			Grant {
				key: room.key().clone(),
				scope,
				editor: Arc::from("editor"),
				expires_at: None,
			},
			limits,
		)
	}

	/// An update appending one block with `text` to `source`. Later calls
	/// depend on earlier ones.
	fn append(source: &Doc, text: &str) -> Vec<u8> {
		let blocks = source.get_or_insert_array(keys::ROOT);
		let mut txn = source.transact_mut();
		let block = blocks.push_back(&mut txn, MapPrelim::default());
		block.insert(&mut txn, keys::TYPE, "paragraph");
		block.insert(&mut txn, keys::TEXT, yrs::TextPrelim::new(text));
		txn.encode_update_v1()
	}

	/// A room holding one block with `text` in it, admitted under `limits`.
	fn room_holding(text: &str, limits: Limits) -> Arc<Room> {
		let room = room();
		let update = append(&Doc::with_client_id(1), text);
		assert!(
			room.apply(None, &Arc::from("writer"), &update, limits)
				.expect("applies")
		);
		room
	}

	/// A room holding a document of 16 KiB.
	fn large_room() -> Arc<Room> {
		room_holding(&"x".repeat(LARGE_DOCUMENT_BYTES), LIMITS)
	}

	/// Publish the presence state `json` for `PRESENCE_CLIENT_ID`, as peer 1.
	fn publish(room: &Room, json: &str) {
		room.apply_awareness(
			1,
			AwarenessUpdate {
				clients: HashMap::from([(
					ClientID::new(PRESENCE_CLIENT_ID),
					AwarenessUpdateEntry {
						clock: 1,
						json: json.into(),
					},
				)]),
			},
		);
	}

	/// `message` packed `count` times into one frame.
	fn packed(message: &[u8], count: usize) -> Vec<u8> {
		let mut frame = Vec::with_capacity(message.len() * count);

		for _ in 0..count {
			frame.extend_from_slice(message);
		}

		frame
	}

	fn step1() -> Vec<u8> {
		protocol::step1(&StateVector::default())
	}

	fn awareness_query() -> Vec<u8> {
		Message::AwarenessQuery.encode_v1()
	}

	/// The y-protocols bytes `result` was answered with; a refused frame is
	/// answered with none.
	fn answered_bytes(result: Result<Vec<Reply>, Malformed>) -> usize {
		result.unwrap_or_default().iter().map(reply_bytes).sum()
	}

	#[test]
	fn a_frame_of_packed_sync_step1_messages_is_refused() {
		let room = large_room();
		let session = session(&room, PEER_ID, Scope::Read, LIMITS);
		let frame = packed(&step1(), 100);

		let bytes = answered_bytes(session.handle(&frame));

		assert!(
			bytes <= MAX_AMPLIFICATION_FACTOR * frame.len(),
			"one read-only frame produced {bytes} bytes of replies for a {} byte frame",
			frame.len()
		);
		assert!(matches!(session.handle(&frame), Err(Malformed)));
	}

	#[test]
	fn a_frame_of_packed_awareness_queries_is_refused() {
		let room = room();
		// The largest presence state a peer may publish.
		publish(&room, &format!("\"{}\"", "x".repeat(MAX_STATE_BYTES - 2)));
		assert!(room.awareness().is_some(), "the room has presence");
		let session = session(&room, PEER_ID, Scope::Read, LIMITS);
		let frame = packed(&awareness_query(), 100);

		let bytes = answered_bytes(session.handle(&frame));

		assert!(
			bytes <= MAX_AMPLIFICATION_FACTOR * frame.len(),
			"one read-only frame produced {bytes} bytes of replies for a {} byte frame",
			frame.len()
		);
		assert!(matches!(session.handle(&frame), Err(Malformed)));
	}

	#[test]
	fn a_step1_is_answered_once_per_frame() {
		let room = large_room();
		let session = session(&room, PEER_ID, Scope::Read, LIMITS);
		let frame = packed(&step1(), 4);

		let replies = session.handle(&frame).expect("accepted");

		assert_eq!(
			replies,
			vec![
				Reply::Message(room.step2(&StateVector::default())),
				Reply::Step1(room.step1()),
			]
		);
	}

	#[test]
	fn an_awareness_query_is_answered_once_per_frame() {
		let room = room();
		publish(&room, "\"here\"");
		let session = session(&room, PEER_ID, Scope::Read, LIMITS);
		let frame = packed(&awareness_query(), 4);

		let replies = session.handle(&frame).expect("accepted");

		assert_eq!(
			replies,
			vec![Reply::Message(room.awareness().expect("presence"))]
		);
	}

	#[test]
	fn one_message_more_than_the_limit_refuses_the_frame() {
		let room = large_room();
		let session = session(&room, PEER_ID, Scope::Read, LIMITS);
		let step1 = step1();

		let replies = session
			.handle(&packed(&step1, MAX_FRAME_MESSAGES))
			.expect("accepted");
		assert_eq!(replies.len(), 2);
		assert!(matches!(
			session.handle(&packed(&step1, MAX_FRAME_MESSAGES + 1)),
			Err(Malformed)
		));
	}

	#[test]
	fn replies_to_one_frame_may_not_exceed_the_cap_together() {
		// A 1 KiB document limit caps a frame's replies at 2 KiB.
		let limits = Limits {
			max_document_bytes: 1 << 10,
			..LIMITS
		};
		let room = room_holding(&"x".repeat(CAPPED_DOCUMENT_BYTES), limits);
		publish(&room, &format!("\"{}\"", "x".repeat(CAPPED_PRESENCE_BYTES)));
		let session = session(&room, PEER_ID, Scope::Read, limits);
		let cap = 2 * limits.max_document_bytes;
		let step1 = step1();
		let query = awareness_query();

		// Each answer fits the cap on its own, but together they do not.
		assert!(session.handle(&step1).is_ok());
		assert!(session.handle(&query).is_ok());
		let step1_bytes = answered_bytes(session.handle(&step1));
		let presence_bytes = answered_bytes(session.handle(&query));
		assert!(
			step1_bytes + presence_bytes > cap,
			"the answers are {step1_bytes} and {presence_bytes} bytes, the cap {cap}"
		);

		let mut frame = step1;
		frame.extend_from_slice(&query);

		assert!(matches!(session.handle(&frame), Err(Malformed)));
	}

	#[test]
	fn a_frame_of_distinct_messages_is_answered_as_before() {
		let source = Doc::with_client_id(1);
		let room = room();
		let step2 = room.step2(&StateVector::default());
		let state_vector = room.step1();
		let session = session(&room, PEER_ID, Scope::Write, LIMITS);
		let mut frame = step1();
		frame.extend_from_slice(&protocol::update(append(&source, "hello")));
		frame.extend_from_slice(&protocol::update(append(&source, "again")));
		frame.extend_from_slice(&protocol::awareness(AwarenessUpdate {
			clients: HashMap::from([(
				ClientID::new(PEER_ID),
				AwarenessUpdateEntry {
					clock: 1,
					json: "{\"cursor\":1}".into(),
				},
			)]),
		}));
		frame.extend_from_slice(&awareness_query());

		let replies = session.handle(&frame).expect("accepted");

		assert_eq!(
			replies,
			vec![
				Reply::Message(step2),
				Reply::Step1(state_vector.clone()),
				Reply::SyncStatus(true),
				Reply::SyncStatus(true),
				Reply::Message(room.awareness().expect("presence")),
			]
		);
		assert_ne!(room.step1(), state_vector);
	}

	#[test]
	fn handle_without_step1_omits_step1_and_enforces_frame_bounds() {
		let room = large_room();
		let session = session(&room, PEER_ID, Scope::Read, LIMITS);
		let step1 = step1();

		let replies = session
			.handle_with_step1(&packed(&step1, 4), false)
			.expect("accepted");
		assert_eq!(
			replies,
			vec![Reply::Message(room.step2(&StateVector::default()))]
		);

		assert!(matches!(
			session.handle_with_step1(&packed(&step1, MAX_FRAME_MESSAGES + 1), false),
			Err(Malformed)
		));
	}
}
