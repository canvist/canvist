//! One peer's session with one room, independent of the transport.
//!
//! The session reads `canvist-sync` v1 messages and decides what to apply,
//! broadcast, and answer. The direct (`/v1/sync`) and multiplexed
//! (`/v1/hocuspocus`) transports only frame the bytes.

use std::sync::Arc;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use axum::body::Bytes;
use canvist_crdt::DecodeLimits;
use canvist_crdt::SyncMessage;
use canvist_crdt::decode_version_vector;
use canvist_crdt::protocol::decode_message;
use tokio::time::Instant;

use super::room::Limits;
use super::room::PeerId;
use super::room::Room;
use super::validate;
use super::validate::Rejected;
use crate::auth::AuthError;
use crate::auth::LEEWAY_SECONDS;
use crate::auth::MAX_TOKEN_SECONDS;
use crate::auth::Principal;
use crate::auth::Scope;
use crate::names::DocumentKey;
use crate::names::DocumentName;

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
	/// A direct `canvist-sync` v1 message frame.
	Message(Bytes),
	/// The room's sync step 1, answering the peer's step 1 on multiplexed
	/// connections (direct peers already receive step 1 on connect).
	Step1(Bytes),
	/// Whether an update was accepted (multiplexed peers track unsaved changes).
	SyncStatus(bool),
}

/// A message the session could not read.
#[derive(Debug, thiserror::Error)]
#[error("malformed canvist-sync message")]
pub struct Malformed;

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

	/// What the server sends when a direct peer connects: its version vector
	/// and everyone's presence, shared zero-copy across concurrent joiners.
	pub fn greeting(&self) -> Vec<Bytes> {
		std::iter::once(self.room.step1())
			.chain(self.room.awareness())
			.collect()
	}

	/// Handle one direct `canvist-sync` v1 binary frame.
	pub fn handle(&self, frame: &[u8]) -> Result<Vec<Reply>, Malformed> {
		self.handle_with_step1(frame, true)
	}

	/// Handle one direct `canvist-sync` v1 binary frame, skipping encoding
	/// `Reply::Step1` when the transport does not send it.
	pub fn handle_with_step1(
		&self,
		frame: &[u8],
		include_step1: bool,
	) -> Result<Vec<Reply>, Malformed> {
		let message =
			decode_message(frame, DecodeLimits::relay_default()).map_err(|_| Malformed)?;
		self.handle_sync_message_with_step1(message, include_step1)
	}

	/// Async variant of [`Self::handle_with_step1`] that offloads large
	/// uncached `SyncStep2` snapshot/diff encoding to the blocking pool.
	pub async fn handle_with_step1_async(
		&self,
		frame: &[u8],
		include_step1: bool,
	) -> Result<Vec<Reply>, Malformed> {
		let message =
			decode_message(frame, DecodeLimits::relay_default()).map_err(|_| Malformed)?;
		self.handle_sync_message_with_step1_async(message, include_step1)
			.await
	}

	/// Handle one already-decoded [`SyncMessage`].
	pub fn handle_sync_message(&self, message: SyncMessage) -> Result<Vec<Reply>, Malformed> {
		self.handle_sync_message_with_step1(message, true)
	}

	/// Async variant of [`Self::handle_sync_message`] that offloads large
	/// uncached `SyncStep2` snapshot/diff encoding to the blocking pool.
	pub async fn handle_sync_message_async(
		&self,
		message: SyncMessage,
	) -> Result<Vec<Reply>, Malformed> {
		self.handle_sync_message_with_step1_async(message, true)
			.await
	}

	fn handle_sync_message_with_step1(
		&self,
		message: SyncMessage,
		include_step1: bool,
	) -> Result<Vec<Reply>, Malformed> {
		let mut replies = Vec::new();

		match message {
			SyncMessage::SyncStep1(vector_bytes) => {
				let vector = decode_version_vector(&vector_bytes, DecodeLimits::relay_default())
					.map_err(|_| Malformed)?;
				replies.push(Reply::Message(self.room.step2(&vector)));

				if include_step1 {
					replies.push(Reply::Step1(self.room.step1()));
				}
			}
			SyncMessage::SyncStep2(update) | SyncMessage::Update(update) => {
				replies.push(Reply::SyncStatus(self.apply(&update)));
			}
			SyncMessage::Awareness(update) => self.room.apply_awareness(self.peer, update),
			SyncMessage::QueryAwareness => {
				replies.extend(self.room.awareness().map(Reply::Message));
			}
			SyncMessage::AuthToken(_)
			| SyncMessage::AuthOk(_)
			| SyncMessage::AuthDenied(_)
			| SyncMessage::SyncStatus { .. }
			| SyncMessage::Close(_)
			| SyncMessage::Keepalive => {}
		}

		self.check_reply_bounds(replies)
	}

	async fn handle_sync_message_with_step1_async(
		&self,
		message: SyncMessage,
		include_step1: bool,
	) -> Result<Vec<Reply>, Malformed> {
		if let SyncMessage::SyncStep1(vector_bytes) = message {
			let vector = decode_version_vector(&vector_bytes, DecodeLimits::relay_default())
				.map_err(|_| Malformed)?;
			let mut replies = Vec::with_capacity(if include_step1 { 2 } else { 1 });
			replies.push(Reply::Message(self.room.step2_async(vector).await));

			if include_step1 {
				replies.push(Reply::Step1(self.room.step1()));
			}

			return self.check_reply_bounds(replies);
		}

		self.handle_sync_message_with_step1(message, include_step1)
	}

	fn check_reply_bounds(&self, replies: Vec<Reply>) -> Result<Vec<Reply>, Malformed> {
		let total_bytes: usize = replies.iter().map(reply_bytes).sum();

		if total_bytes > self.max_frame_reply_bytes() {
			return Err(Malformed);
		}

		Ok(replies)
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

	/// The most `canvist-sync` bytes one frame may be answered with: twice the
	/// largest document a room admits.
	fn max_frame_reply_bytes(&self) -> usize {
		self.limits.max_document_bytes.saturating_mul(2)
	}

	/// Leave the room.
	pub fn leave(&self) {
		self.room.leave(self.peer);
	}
}

fn is_empty_update(update: &[u8]) -> bool {
	update.is_empty() || validate::is_empty_delta(update)
}

/// The `canvist-sync` bytes `reply` carries. A sync status carries none.
fn reply_bytes(reply: &Reply) -> usize {
	match reply {
		Reply::Message(bytes) | Reply::Step1(bytes) => bytes.len(),
		Reply::SyncStatus(_) => 0,
	}
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use canvist_crdt::AwarenessDelta;
	use canvist_crdt::CrdtDoc;
	use canvist_crdt::PeerId as CrdtPeerId;
	use canvist_crdt::PeerPresence;
	use canvist_crdt::Value;
	use canvist_crdt::VersionVector;
	use canvist_crdt::protocol::encode_message;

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

	const KIND_DOC_BLOCK: u16 = 100;

	fn append(source: &mut CrdtDoc, text: &str) -> Vec<u8> {
		let before = source.version_vector();
		let index = source.tree().child_count(canvist_crdt::NodeId::ROOT);
		source.insert_node(
			canvist_crdt::NodeId::ROOT,
			index,
			KIND_DOC_BLOCK,
			Some(text),
			canvist_crdt::Track::Untracked,
		);
		source.encode_diff(&before)
	}

	fn room_holding(text: &str, limits: Limits) -> Arc<Room> {
		let room = room();
		let mut doc = CrdtDoc::new(CrdtPeerId::new(1).expect("peer"));
		let update = append(&mut doc, text);
		assert!(
			room.apply(None, &Arc::from("writer"), &update, limits)
				.expect("applies")
		);
		room
	}

	fn large_room() -> Arc<Room> {
		room_holding(&"x".repeat(LARGE_DOCUMENT_BYTES), LIMITS)
	}

	fn publish(room: &Room, text: &str) {
		room.apply_awareness(
			1,
			AwarenessDelta {
				entries: vec![(
					CrdtPeerId::new(PRESENCE_CLIENT_ID).expect("peer"),
					PeerPresence {
						clock: 1,
						state: Some(Value::Str(text.to_owned())),
					},
				)],
			},
		);
	}

	fn packed(message: &[u8], count: usize) -> Vec<u8> {
		let mut frame = Vec::with_capacity(message.len() * count);

		for _ in 0..count {
			frame.extend_from_slice(message);
		}

		frame
	}

	fn step1() -> Vec<u8> {
		protocol::step1(&VersionVector::default())
	}

	fn awareness_query() -> Vec<u8> {
		encode_message(&SyncMessage::QueryAwareness)
	}

	fn answered_bytes(result: Result<Vec<Reply>, Malformed>) -> usize {
		result.unwrap_or_default().iter().map(reply_bytes).sum()
	}

	#[test]
	fn a_frame_of_packed_sync_step1_messages_is_refused() {
		let room = large_room();
		let session = session(&room, PEER_ID, Scope::Read, LIMITS);
		let frame = packed(&step1(), 100);

		let bytes = answered_bytes(session.handle(&frame));

		assert!(bytes <= MAX_AMPLIFICATION_FACTOR * frame.len());
		assert!(matches!(session.handle(&frame), Err(Malformed)));
	}

	#[test]
	fn a_frame_of_packed_awareness_queries_is_refused() {
		let room = room();
		publish(&room, &"x".repeat(MAX_STATE_BYTES - 64));
		assert!(room.awareness().is_some(), "the room has presence");
		let session = session(&room, PEER_ID, Scope::Read, LIMITS);
		let frame = packed(&awareness_query(), 100);

		let bytes = answered_bytes(session.handle(&frame));

		assert!(bytes <= MAX_AMPLIFICATION_FACTOR * frame.len());
		assert!(matches!(session.handle(&frame), Err(Malformed)));
	}

	#[test]
	fn handle_without_step1_omits_step1_and_refuses_packed_frames() {
		let room = large_room();
		let session = session(&room, PEER_ID, Scope::Read, LIMITS);
		let step1 = step1();

		let replies = session.handle_with_step1(&step1, false).expect("accepted");
		assert_eq!(
			replies,
			vec![Reply::Message(room.step2(&VersionVector::default()))]
		);

		assert!(matches!(
			session.handle_with_step1(&packed(&step1, 2), false),
			Err(Malformed)
		));
	}
}
