//! The transport-agnostic `canvist-sync` v1 protocol session.
//!
//! A [`SyncSession`] turns incoming binary frames into model commits and
//! replies, and local changes into outgoing frames. The host moves the bytes
//! over any transport: a WebSocket, WebRTC data channel, IPC pipe, or an
//! in-memory test harness.
//!
//! The handshake exchanges version vectors (`SyncStep1` → `SyncStep2`), and
//! subsequent edits stream as compact binary deltas (`Update`) alongside
//! `O(changed_peers)` presence deltas (`Awareness`).

use std::sync::Arc;

use canvist_crdt::DecodeLimits;
use canvist_crdt::Envelope;
use canvist_crdt::SyncMessage;
use canvist_crdt::decode_version_vector;
use canvist_crdt::protocol::decode_envelope;
use canvist_crdt::protocol::encode_envelope;
use canvist_model::Commit;
use canvist_model::Document;
use canvist_model::Selection;

use crate::Binding;
use crate::CollabError;
use crate::Collaborator;
use crate::Encoding;
use crate::Presence;
use crate::User;

/// How `canvist-sync` v1 messages are framed on the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Framing {
	/// Single-document socket (empty envelope document name, immediate handshake).
	Direct,
	/// Multiplexed authenticated socket: every envelope carries `document`, and
	/// the session authenticates with `token` before syncing.
	Multiplexed {
		/// The document name the server stores this document under.
		document: Arc<str>,
		/// Bearer or room token verified by the server; empty when unneeded.
		token: Arc<str>,
	},
}

/// The result of handling one incoming binary frame.
#[derive(Debug)]
pub struct Received {
	/// The model commit mirroring remote changes, often empty.
	pub commit: Commit,
	/// Frames to send back to the peer, in order.
	pub replies: Vec<Vec<u8>>,
}

/// One connection's worth of `canvist-sync` state around a [`Binding`] and its
/// [`Presence`].
#[derive(Debug)]
pub struct SyncSession {
	binding: Binding,
	presence: Presence,
	framing: Framing,
	synced: bool,
	limits: DecodeLimits,
}

impl SyncSession {
	/// A session for `binding` and `presence`, framed as `framing`.
	pub fn new(binding: Binding, presence: Presence, framing: Framing) -> Self {
		Self {
			binding,
			presence,
			framing,
			synced: false,
			limits: DecodeLimits::default(),
		}
	}

	/// Override the [`DecodeLimits`] enforced on incoming wire frames.
	pub fn set_decode_limits(&mut self, limits: DecodeLimits) {
		self.limits = limits;
		self.binding.crdt_mut().set_decode_limits(limits);
	}

	/// The binding.
	pub const fn binding(&self) -> &Binding {
		&self.binding
	}

	/// The binding, for local commits, undo, and redo.
	pub fn binding_mut(&mut self) -> &mut Binding {
		&mut self.binding
	}

	/// The presence.
	pub const fn presence(&self) -> &Presence {
		&self.presence
	}

	/// The presence, to publish this peer's selection.
	pub fn presence_mut(&mut self) -> &mut Presence {
		&mut self.presence
	}

	/// Publish who this peer is and where its selection is in `doc`; the next
	/// [`SyncSession::flush`] sends it.
	pub fn set_presence(&mut self, doc: &Document, user: &User, selection: Option<Selection>) {
		self.presence
			.set_local((&self.binding, doc), user, selection);
	}

	/// Every other connected peer, with selections resolved against `doc`.
	pub fn collaborators(&self, doc: &Document) -> Vec<Collaborator> {
		self.presence.collaborators(&self.binding, doc)
	}

	/// Whether the peer has sent everything this session was missing.
	pub const fn is_synced(&self) -> bool {
		self.synced
	}

	/// The frames to send once the connection opens.
	pub fn open(&mut self) -> Vec<Vec<u8>> {
		self.synced = false;

		match &self.framing {
			Framing::Direct => self.greeting(),
			Framing::Multiplexed { token, .. } => {
				vec![self.frame(SyncMessage::AuthToken(token.to_string()))]
			}
		}
	}

	/// Handle one incoming binary frame.
	pub fn receive(&mut self, doc: &mut Document, data: &[u8]) -> Result<Received, CollabError> {
		let mut received = Received {
			commit: doc.transaction().commit(),
			replies: Vec::new(),
		};
		let envelope = decode_envelope(data, self.limits)?;

		if !self.matches_document(&envelope.document) {
			return Ok(received);
		}

		self.handle_message(doc, envelope.message, &mut received)?;

		Ok(received)
	}

	/// Frames for everything that changed locally since the last call: document
	/// updates (local commits, undo, and redo) and changed presence state.
	pub fn flush(&mut self) -> Vec<Vec<u8>> {
		let mut messages: Vec<Vec<u8>> = self
			.binding
			.take_updates()
			.into_iter()
			.map(|update| self.frame(SyncMessage::Update(update)))
			.collect();

		if let Some(delta) = self.presence.take_local_change() {
			messages.push(self.frame(SyncMessage::Awareness(delta)));
		}

		messages
	}

	fn greeting(&self) -> Vec<Vec<u8>> {
		let mut frames = vec![self.frame(SyncMessage::SyncStep1(self.binding.state_vector()))];
		let awareness = self.presence.full_delta();

		if !awareness.is_empty() {
			frames.push(self.frame(SyncMessage::Awareness(awareness)));
		}

		frames
	}

	fn matches_document(&self, document: &str) -> bool {
		match &self.framing {
			Framing::Direct => true,
			Framing::Multiplexed {
				document: expected, ..
			} => document == expected.as_ref(),
		}
	}

	fn handle_message(
		&mut self,
		doc: &mut Document,
		message: SyncMessage,
		received: &mut Received,
	) -> Result<(), CollabError> {
		match message {
			SyncMessage::SyncStep1(vector_bytes) => {
				let vector = decode_version_vector(&vector_bytes, self.limits)?;
				let diff = self.binding.encode_diff_from(&vector);
				received
					.replies
					.push(self.frame(SyncMessage::SyncStep2(diff)));
			}
			SyncMessage::SyncStep2(update) => {
				self.apply(doc, &update, received)?;
				self.synced = true;
			}
			SyncMessage::Update(update) => self.apply(doc, &update, received)?,
			SyncMessage::Awareness(delta) => self.presence.apply_delta(&delta),
			SyncMessage::QueryAwareness => {
				let full = self.presence.full_delta();
				received
					.replies
					.push(self.frame(SyncMessage::Awareness(full)));
			}
			SyncMessage::AuthOk(_) => received.replies.extend(self.greeting()),
			SyncMessage::AuthDenied(reason) => return Err(CollabError::PermissionDenied(reason)),
			SyncMessage::Close(reason) => return Err(CollabError::Closed(reason)),
			SyncMessage::AuthToken(_) | SyncMessage::SyncStatus { .. } | SyncMessage::Keepalive => {
			}
		}

		Ok(())
	}

	fn apply(
		&mut self,
		doc: &mut Document,
		update: &[u8],
		received: &mut Received,
	) -> Result<(), CollabError> {
		let commit = self.binding.apply_update(doc, update, Encoding::V1)?;
		received.commit = crate::binding::compose(
			std::mem::replace(&mut received.commit, doc.transaction().commit()),
			commit,
			doc,
		);

		Ok(())
	}

	fn frame(&self, message: SyncMessage) -> Vec<u8> {
		let document = match &self.framing {
			Framing::Direct => String::new(),
			Framing::Multiplexed { document, .. } => document.to_string(),
		};

		encode_envelope(&Envelope { document, message })
	}
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use canvist_model::BlockSpec;
	use canvist_model::Schema;

	use super::*;

	fn test_schema() -> Arc<Schema> {
		Arc::new(
			Schema::builder()
				.block(BlockSpec::text("paragraph"))
				.build()
				.expect("schema"),
		)
	}

	#[test]
	fn multiplexed_open_sends_auth_token_for_document() {
		let binding = Binding::with_client_id(test_schema(), 1).expect("binding");
		let presence = Presence::new(&binding);
		let mut session = SyncSession::new(
			binding,
			presence,
			Framing::Multiplexed {
				document: Arc::from("notes"),
				token: Arc::from("secret"),
			},
		);

		let frames = session.open();
		assert_eq!(frames.len(), 1);
		let env = decode_envelope(&frames[0], DecodeLimits::default()).expect("decodes");
		assert_eq!(env.document, "notes");
		assert_eq!(env.message, SyncMessage::AuthToken("secret".to_owned()));
	}

	#[test]
	fn multiplexed_messages_for_other_documents_are_skipped() {
		let schema = test_schema();
		let mut doc = Document::empty(schema.clone(), 1);
		let binding = Binding::with_client_id(schema, 1).expect("binding");
		let presence = Presence::new(&binding);
		let mut session = SyncSession::new(
			binding,
			presence,
			Framing::Multiplexed {
				document: Arc::from("notes"),
				token: Arc::from("secret"),
			},
		);

		let foreign = encode_envelope(&Envelope {
			document: "other".to_owned(),
			message: SyncMessage::Close("bye".to_owned()),
		});
		let received = session.receive(&mut doc, &foreign).expect("ignored");
		assert!(received.replies.is_empty());
		assert!(received.commit.is_empty());
	}
}
