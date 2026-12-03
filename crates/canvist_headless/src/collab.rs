//! Collaboration: a document as a native `canvist_crdt` peer, and a
//! `canvist-sync` v1 endpoint for servers.
//!
//! A shared [`Doc`] mirrors every change into a native CRDT document through a
//! [`Binding`], so local commands become compact binary deltas and updates from
//! other peers change the document. [`Doc::receive_sync`] speaks the
//! `canvist-sync` v1 protocol from the server's side: it answers the sender and
//! says what to relay to every other connection.

use canvist_collab::Binding;
use canvist_collab::CollabError;
use canvist_collab::Encoding;
use canvist_collab::Track;
use canvist_collab::canvist_crdt::DecodeLimits;
use canvist_collab::canvist_crdt::VersionVector;
use canvist_collab::canvist_crdt::codec::delta;
use canvist_collab::canvist_crdt::encode_version_vector;
use canvist_collab::protocol::SyncMessage;
use canvist_collab::protocol::decode_message;
use canvist_collab::protocol::encode_message;
use canvist_core::KeyPress;
use canvist_core::Update;
use canvist_core::parse_binding;
use canvist_model::BlockTree;
use canvist_model::Commit;
use canvist_model::Document;
use canvist_model::InlineText;

use crate::Doc;
use crate::Engine;
use crate::HeadlessError;

/// The History extension's keys and whether each redoes. A shared document
/// answers them, and its `undo` and `redo` commands, with the shared
/// history, which never reverts a collaborator's work.
const HISTORY_KEYS: [(&str, bool); 3] = [("Mod-z", false), ("Mod-Shift-z", true), ("Mod-y", true)];

/// The `canvist-sync` v1 message a client sends to join a shared document it
/// has no state for: sync step 1 with an empty version vector, which a server
/// answers with the whole document in sync step 2. Pass that answer to
/// [`Engine::join_sync`].
#[must_use]
pub fn join_message() -> Vec<u8> {
	let empty_vv = encode_version_vector(&VersionVector::default());

	encode_message(&SyncMessage::SyncStep1(empty_vv))
}

/// What to send after [`Doc::receive_sync`] handled a message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncReply {
	/// Messages for the connection the message came from.
	pub reply: Vec<Vec<u8>>,
	/// Messages for every other connection to this document.
	pub broadcast: Vec<Vec<u8>>,
	/// Whether the document changed.
	pub changed: bool,
}

/// How well the shared state fits the schema, from [`Doc::validate`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Validation {
	/// Items in the shared document the schema rejects, such as blocks of
	/// types no extension registered. They are hidden from the document but
	/// kept in the shared state.
	pub rejected_blocks: u32,
	/// Whether updates are waiting for earlier updates that have not
	/// arrived.
	pub waiting: bool,
}

impl Validation {
	/// Whether everything in the shared state is shown in the document.
	#[must_use]
	pub fn is_valid(self) -> bool {
		self.rejected_blocks == 0 && !self.waiting
	}
}

impl<H: Copy> Engine<H> {
	/// Join a shared document from encoded collaborative `state` (such as
	/// [`Doc::encode_state`] returns) as peer `client_id`, which must be
	/// non-zero and unique among peers.
	///
	/// A canvist document always has a block, so joining an empty shared
	/// document writes one empty paragraph into it.
	pub fn from_state(&self, state: &[u8], client_id: u64) -> Result<Doc, HeadlessError> {
		let mut binding = Binding::with_client_id(self.schema().clone(), client_id)?;
		let mut doc = Document::empty(self.schema().clone(), self.client());
		binding.apply_update(&mut doc, state, Encoding::V1)?;
		ensure_block(&mut doc, &mut binding)?;

		let mut shared = self.wrap(doc)?;
		shared.shared = Some(binding);
		Ok(shared)
	}

	/// Alias for [`Engine::from_state`].
	pub fn from_yjs(&self, state: &[u8], client_id: u64) -> Result<Doc, HeadlessError> {
		self.from_state(state, client_id)
	}

	/// Join a shared document from a server's `canvist-sync` `message`, after
	/// sending it [`join_message`]: the document, joined as peer `client_id`,
	/// once the message holds sync step 2. Returns `None` while it doesn't:
	/// what arrives before step 2 is already part of it.
	///
	/// Joining an empty shared document writes one empty paragraph into it,
	/// which [`Doc::flush_sync`] then sends.
	pub fn join_sync(
		&self,
		message: &[u8],
		client_id: u64,
	) -> Result<Option<(Doc, SyncReply)>, HeadlessError> {
		let decoded =
			decode_message(message, DecodeLimits::default()).map_err(CollabError::from)?;
		let SyncMessage::SyncStep2(state) = decoded else {
			return Ok(None);
		};

		let doc = self.from_state(&state, client_id)?;

		Ok(Some((doc, SyncReply::default())))
	}
}

impl Doc {
	/// Start sharing this document as peer `client_id`: its content becomes the
	/// shared state, which other peers join from [`Doc::encode_state`] or
	/// through [`Doc::receive_sync`]. This peer is the first, so nothing waits
	/// in [`Doc::take_updates`] afterwards.
	pub fn share(&mut self, client_id: u64) -> Result<(), HeadlessError> {
		if self.shared.is_some() {
			return Err(HeadlessError::AlreadyShared);
		}

		let mut binding = Binding::with_client_id(self.document().schema().clone(), client_id)?;
		binding.seed(self.document())?;
		// Peers receive the seeded content as the shared state when they join,
		// so it is not an update to broadcast.
		binding.take_updates();
		self.shared = Some(binding);
		Ok(())
	}

	/// Whether the document is shared.
	#[must_use]
	pub fn is_shared(&self) -> bool {
		self.shared.is_some()
	}

	/// Integrate a binary update from another peer. Updates may arrive in any
	/// order and more than once. Returns whether the document changed.
	pub fn apply_update(&mut self, update: &[u8]) -> Result<bool, HeadlessError> {
		Ok(self.integrate(update)?.doc_changed())
	}

	/// [`Doc::apply_update`], returning the editor update it made.
	fn integrate(&mut self, update: &[u8]) -> Result<Update, HeadlessError> {
		// A collaborator's change takes no time here: echoing an update to its
		// sender must not split the sender's typing into separate undo steps.
		let mut env = canvist_core::Env::headless(self.clock);
		let binding = self.shared.as_mut().ok_or(HeadlessError::NotShared)?;
		let update = self.editor.apply_external(&mut env, |doc| {
			let commit = binding.apply_update(doc, update, Encoding::V1)?;
			with_block(commit, doc, binding)
		})?;
		self.record(&update);

		Ok(update)
	}

	/// The whole shared state as one deterministic snapshot, to persist or send
	/// to a peer that is joining.
	pub fn encode_state(&self) -> Result<Vec<u8>, HeadlessError> {
		Ok(self.binding()?.encode_state(Encoding::V1))
	}

	/// The encoded version vector, which a peer answers with what this one lacks.
	pub fn state_vector(&self) -> Result<Vec<u8>, HeadlessError> {
		Ok(self.binding()?.state_vector())
	}

	/// Everything a peer at `state_vector` is missing, as one update.
	pub fn encode_diff(&self, state_vector: &[u8]) -> Result<Vec<u8>, HeadlessError> {
		Ok(self.binding()?.encode_diff(state_vector, Encoding::V1)?)
	}

	/// Drain the binary updates this peer produced (local commands, undo, and
	/// redo) for broadcasting.
	pub fn take_updates(&mut self) -> Result<Vec<Vec<u8>>, HeadlessError> {
		Ok(self.binding_mut()?.take_updates())
	}

	/// Check the shared state against the schema.
	pub fn validate(&self) -> Result<Validation, HeadlessError> {
		let binding = self.binding()?;

		Ok(Validation {
			rejected_blocks: binding.rejected_blocks(),
			waiting: binding.is_waiting(),
		})
	}

	/// The `canvist-sync` message to send a client when it connects: sync step
	/// 1, asking for whatever this document is missing.
	pub fn sync_start(&self) -> Result<Vec<u8>, HeadlessError> {
		let state = self.binding()?.state_vector();

		Ok(encode_message(&SyncMessage::SyncStep1(state)))
	}

	/// Handle one binary `canvist-sync` v1 message from a client connection.
	///
	/// - Sync step 1 is answered with the updates the client lacks.
	/// - Sync step 2 and updates are applied and relayed to the other
	///   connections.
	/// - Awareness (presence) is relayed without being interpreted.
	pub fn receive_sync(&mut self, message: &[u8]) -> Result<SyncReply, HeadlessError> {
		self.receive_sync_changes(message).map(|(sync, _)| sync)
	}

	/// [`Doc::receive_sync`], also returning the commit of every update that
	/// changed the document, in order. Interactive hosts pass each to their
	/// layout (`DocumentLayout::apply`) so only the changed blocks lay out
	/// again.
	pub fn receive_sync_changes(
		&mut self,
		message: &[u8],
	) -> Result<(SyncReply, Vec<Commit>), HeadlessError> {
		let mut sync = SyncReply::default();
		let mut commits = Vec::new();
		let decoded =
			decode_message(message, DecodeLimits::default()).map_err(CollabError::from)?;
		self.handle(decoded, &mut sync, &mut commits)?;

		let follow_ups = self.flush_sync()?;
		sync.reply.extend(follow_ups.iter().cloned());
		sync.broadcast.extend(follow_ups);
		Ok((sync, commits))
	}

	/// Whether `press` is one of the History extension's undo or redo keys
	/// (`Some(redo)`) on a shared document that registers History. Hosts
	/// that handle keys themselves answer it with [`Doc::history_step`].
	#[must_use]
	pub fn shared_history_key(&self, press: KeyPress<'_>) -> Option<bool> {
		self.shared_history_command("undo")?;
		let platform = self.editor.platform();
		let key = press.key.to_lowercase();

		HISTORY_KEYS.iter().find_map(|&(binding, redo)| {
			let (bound, modifiers) = parse_binding(binding, platform).ok()?;
			(bound == key && modifiers == press.modifiers).then_some(redo)
		})
	}

	/// Whether command `name` is History's `undo` or `redo` (`Some(redo)`)
	/// on a shared document that registers History. Hosts that run commands
	/// themselves answer it with [`Doc::history_step`].
	#[must_use]
	pub fn shared_history_command(&self, name: &str) -> Option<bool> {
		let redo = match name {
			"undo" => false,
			"redo" => true,
			_ => return None,
		};
		let registered = self
			.editor
			.command_named(name, &canvist_model::Attrs::default())
			.is_ok();

		(self.shared.is_some() && registered).then_some(redo)
	}

	/// The local changes since the last call as `canvist-sync` update messages
	/// for every connection. Call it after running commands on a shared
	/// document.
	pub fn flush_sync(&mut self) -> Result<Vec<Vec<u8>>, HeadlessError> {
		Ok(self
			.take_updates()?
			.into_iter()
			.map(|update| encode_message(&SyncMessage::Update(update)))
			.collect())
	}

	fn handle(
		&mut self,
		message: SyncMessage,
		sync: &mut SyncReply,
		commits: &mut Vec<Commit>,
	) -> Result<(), HeadlessError> {
		match message {
			SyncMessage::SyncStep1(state) => {
				let diff = self.encode_diff(&state)?;
				sync.reply
					.push(encode_message(&SyncMessage::SyncStep2(diff)));
			}
			SyncMessage::SyncStep2(update) | SyncMessage::Update(update) => {
				if !is_empty_update(&update) {
					let applied = self.integrate(&update)?;

					if applied.doc_changed() {
						sync.changed = true;
						commits.push(applied.commit);
					}

					sync.broadcast
						.push(encode_message(&SyncMessage::Update(update)));
				}
			}
			SyncMessage::Awareness(delta) => {
				sync.broadcast
					.push(encode_message(&SyncMessage::Awareness(delta)));
			}
			SyncMessage::QueryAwareness
			| SyncMessage::AuthToken(_)
			| SyncMessage::AuthOk(_)
			| SyncMessage::AuthDenied(_)
			| SyncMessage::SyncStatus { .. }
			| SyncMessage::Close(_)
			| SyncMessage::Keepalive => {}
		}

		Ok(())
	}

	/// Mirror a local update into the shared state, applying any follow-up
	/// the binding returns and joining it to the update's commit.
	pub(crate) fn mirror_local(&mut self, update: &mut Update) -> Result<(), HeadlessError> {
		let Some(binding) = self.shared.as_mut() else {
			return Ok(());
		};

		if !update.doc_changed() {
			return Ok(());
		}

		// Typing a word is one undo step, as it is without collaboration.
		let track = if self.grouping.joins(update, self.clock) {
			Track::Merge
		} else {
			Track::Step
		};
		let mut env = canvist_core::Env::headless(std::time::Duration::ZERO);
		let follow_up = self.editor.apply_external(&mut env, |doc| {
			let follow_up = binding.apply_local(doc, &update.commit, track)?;
			with_block(follow_up, doc, binding)
		})?;

		if !follow_up.commit.is_empty() {
			append(&mut update.commit, follow_up.commit);
		}

		Ok(())
	}

	/// Undo or redo this peer's own changes through the shared history,
	/// which never reverts a collaborator's work.
	pub(crate) fn undo_shared(&mut self, redo: bool) -> Result<Option<Update>, HeadlessError> {
		self.grouping.close();
		let mut env = self.env();
		let binding = self.shared.as_mut().ok_or(HeadlessError::NotShared)?;
		let mut applied = false;

		let update = self.editor.apply_external(&mut env, |doc| {
			let commit = if redo {
				binding.redo(doc)?
			} else {
				binding.undo(doc)?
			};
			applied = commit.is_some();
			let commit = commit.unwrap_or_else(|| doc.transaction().commit());
			with_block(commit, doc, binding)
		})?;
		self.record(&update);

		Ok(applied.then_some(update))
	}

	fn binding(&self) -> Result<&Binding, HeadlessError> {
		self.shared.as_ref().ok_or(HeadlessError::NotShared)
	}

	fn binding_mut(&mut self) -> Result<&mut Binding, HeadlessError> {
		self.shared.as_mut().ok_or(HeadlessError::NotShared)
	}
}

fn is_empty_update(bytes: &[u8]) -> bool {
	if bytes.is_empty() {
		return true;
	}

	bytes.len() >= 4
		&& bytes[..4] == canvist_collab::canvist_crdt::codec::DELTA_MAGIC
		&& delta::decode_delta(bytes, DecodeLimits::default()).is_ok_and(|ops| ops.is_empty())
}

/// `commit`, followed by the empty paragraph [`ensure_block`] adds when the
/// shared state left the document without blocks.
fn with_block(
	commit: Commit,
	doc: &mut Document,
	binding: &mut Binding,
) -> Result<Commit, HeadlessError> {
	Ok(match ensure_block(doc, binding)? {
		Some(added) => then(commit, added),
		None => commit,
	})
}

/// Give a document the shared state emptied one empty paragraph, mirrored
/// to the shared state without an undo step. The editor would otherwise
/// add it on its own, out of the binding's sight.
fn ensure_block(
	doc: &mut Document,
	binding: &mut Binding,
) -> Result<Option<Commit>, HeadlessError> {
	if !doc.children(None).is_empty() {
		return Ok(None);
	}

	let kind = doc.schema().default_text_block();
	let mut transaction = doc.transaction();
	let id = transaction.allocate_id()?;
	transaction.insert_blocks(None, 0, vec![BlockTree::text(id, kind, InlineText::new())])?;
	let added = transaction.commit();
	let follow_up = binding.apply_local(doc, &added, Track::Untracked)?;

	Ok(Some(then(added, follow_up)))
}

/// Two consecutive commits as one.
fn then(mut first: Commit, second: Commit) -> Commit {
	append(&mut first, second);
	first
}

/// Make `first` the commit of itself followed by `second`.
fn append(first: &mut Commit, second: Commit) {
	first.steps.extend(second.steps);
	first.inverses.extend(second.inverses);
	first.maps.extend(second.maps);
	first.touched.extend(second.touched);
	canvist_model::sort_block_ids(&mut first.touched);
	first.touched.dedup();
	first.structural |= second.structural;
	first.version = first.version.max(second.version);
}
