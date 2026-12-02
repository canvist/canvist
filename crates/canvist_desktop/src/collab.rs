//! Collaboration over `canvist-sync` v1 (feature `collab`): the editor's
//! document as a peer of a `canvist-sync` server.
//!
//! A client that joins a room takes the room's content: [`DesktopEditor::connect`]
//! asks the server for everything, and the editor switches to the shared
//! document when the answer arrives. Sharing the local document instead
//! ([`DesktopEditor::share`]) suits the first peer of a new room.

use canvist_headless::HeadlessError;
use canvist_headless::canvist_collab::CollabError;
use canvist_headless::canvist_collab::canvist_crdt::DecodeLimits;
use canvist_headless::canvist_collab::protocol::SyncMessage;
use canvist_headless::canvist_collab::protocol::decode_message;
use canvist_headless::join_message;

use crate::DesktopEditor;
use crate::DesktopResult;

/// A join waiting for the server's state.
#[derive(Clone, Debug, Default)]
pub(crate) struct Joining {
	client_id: Option<u64>,
	/// Messages that arrived before the state, handled once joined.
	held: Vec<Vec<u8>>,
}

impl<Handles: Copy> DesktopEditor<Handles> {
	/// Start joining a shared room as peer `client_id`, which must be non-zero
	/// and unique among peers. Send the returned message to the server; the
	/// editor switches to the room's document when [`DesktopEditor::receive_sync`]
	/// gets the server's state.
	#[must_use]
	pub fn connect(&mut self, client_id: u64) -> Vec<u8> {
		self.joining = Joining {
			client_id: Some(client_id),
			held: Vec::new(),
		};
		join_message()
	}

	/// Join a shared document from encoded collaborative `state` as peer
	/// `client_id`. The editor's document is replaced.
	pub fn join(&mut self, state: &[u8], client_id: u64) -> DesktopResult<()> {
		let doc = self.engine.from_state(state, client_id)?;
		self.joining = Joining::default();
		self.set_doc(doc)
	}

	/// Start sharing the current document as peer `client_id`: its content
	/// becomes the shared state that other peers join.
	pub fn share(&mut self, client_id: u64) -> DesktopResult<()> {
		Ok(self.doc.share(client_id)?)
	}

	/// The `canvist-sync` message that asks a server for whatever a shared
	/// document is missing, as on reconnecting.
	pub fn sync_start(&self) -> DesktopResult<Vec<u8>> {
		Ok(self.doc.sync_start()?)
	}

	/// Handle one `canvist-sync` message from the server, returning the messages
	/// to send back. Collaborators' changes lay out incrementally, and the
	/// selection moves with the text around it.
	pub fn receive_sync(&mut self, message: &[u8]) -> DesktopResult<Vec<Vec<u8>>> {
		if let Some(client_id) = self.joining.client_id {
			return self.receive_while_joining(message, client_id);
		}

		let (sync, commits) = self.doc.receive_sync_changes(message)?;

		if sync.changed {
			self.track(&commits);
		}

		Ok(sync.reply)
	}

	/// The local changes since the last call, as `canvist-sync` update messages
	/// for the server. Call it after handling input.
	pub fn flush_sync(&mut self) -> DesktopResult<Vec<Vec<u8>>> {
		if self.joining.client_id.is_some() {
			return Ok(Vec::new());
		}

		Ok(self.doc.flush_sync()?)
	}

	/// Whether the document is shared.
	#[must_use]
	pub fn is_shared(&self) -> bool {
		self.doc.is_shared()
	}

	/// Look for the server's state, join with it, then handle what was held
	/// back.
	fn receive_while_joining(
		&mut self,
		message: &[u8],
		client_id: u64,
	) -> DesktopResult<Vec<Vec<u8>>> {
		let decoded = decode_message(message, DecodeLimits::default())
			.map_err(|error| HeadlessError::from(CollabError::from(error)))?;

		let SyncMessage::SyncStep2(state) = decoded else {
			self.joining.held.push(message.to_vec());

			return Ok(Vec::new());
		};

		let held = std::mem::take(&mut self.joining.held);
		self.join(&state, client_id)?;

		// The room may have been empty, in which case joining wrote a first
		// paragraph that the server needs too.
		let mut replies = self.flush_sync()?;

		for message in held {
			replies.extend(self.receive_sync(&message)?);
		}

		Ok(replies)
	}
}
