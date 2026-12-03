//! The native CRDT binding between one model document and one
//! [`canvist_crdt::CrdtDoc`].

use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use canvist_crdt::CrdtDoc;
use canvist_crdt::DecodeLimits;
use canvist_crdt::NodeId as CrdtNodeId;
use canvist_crdt::PeerId;
use canvist_crdt::Track as CrdtTrack;
use canvist_crdt::VersionVector;
use canvist_model::Commit;
use canvist_model::Document;
use canvist_model::Schema;

use crate::CollabError;
use crate::crdt_doc::CrdtDocMirror;
use crate::crdt_doc::NodeAlloc;
use crate::crdt_doc::codec::to_crdt_track;

static RANDOM_PEER_COUNTER: AtomicU64 = AtomicU64::new(0xB1D0_0000_0000_0001);

/// How a local commit enters the shared undo history.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Track {
	/// Start a new undo step.
	#[default]
	Step,
	/// Join the previous undo step, e.g. the next keystroke of a word.
	Merge,
	/// Leave undo history alone, e.g. for edits an extension makes on its
	/// own.
	Untracked,
}

/// Wire encoding format for shared state and updates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
	/// Native `canvist-crdt` binary format (`CVDL` live deltas / `CVSN` columnar
	/// snapshots).
	#[default]
	V1,
	/// Compact columnar snapshot format (`CVSN`).
	V2,
}

/// Mirrors one [`Document`] into a native [`CrdtDoc`] and back.
///
/// Local commits go in through [`Binding::apply_local`]; updates from other
/// peers come in through [`Binding::apply_update`], which returns the model
/// commit that mirrors them. Updates for other peers, including undo and redo,
/// collect in an outbox drained by [`Binding::take_updates`].
///
/// The binding tracks exactly one document. Changing that document other than
/// through commits passed to [`Binding::apply_local`] makes the two diverge;
/// [`Binding::document`] rebuilds the document from the shared state.
pub struct Binding {
	crdt: CrdtDoc,
	mirror: CrdtDocMirror,
	outbox: Vec<Vec<u8>>,
	/// Set when a remote update failed with [`CollabError::BlockDepthLimit`] so
	/// a subsequent correcting update reconciles all previously held changes.
	pending_full_reconcile: bool,
}

impl std::fmt::Debug for Binding {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("Binding")
			.field("client_id", &self.client_id())
			.field("rejected_blocks", &self.rejected_blocks())
			.finish_non_exhaustive()
	}
}

impl Binding {
	/// A binding over an empty shared document with a unique local peer id.
	pub fn new(schema: Arc<Schema>) -> Result<Self, CollabError> {
		Self::with_client_id(schema, next_client_id())
	}

	/// A binding over an empty shared document with the given non-zero client id,
	/// which must be unique among peers and never reused with lost state.
	pub fn with_client_id(schema: Arc<Schema>, client_id: u64) -> Result<Self, CollabError> {
		let peer = PeerId::new(client_id)?;
		let mut crdt = CrdtDoc::new(peer);
		crdt.set_track_changes(true);

		Ok(Self {
			crdt,
			mirror: CrdtDocMirror::new(schema, CrdtNodeId::ROOT),
			outbox: Vec::new(),
			pending_full_reconcile: false,
		})
	}

	/// This peer's non-zero client identifier.
	pub const fn client_id(&self) -> u64 {
		self.crdt.local_peer().get()
	}

	/// The schema documents of this binding use.
	pub const fn schema(&self) -> &Arc<Schema> {
		self.mirror.schema()
	}

	/// Immutable access to the underlying native [`CrdtDoc`].
	pub const fn crdt(&self) -> &CrdtDoc {
		&self.crdt
	}

	/// Mutable access to the underlying native [`CrdtDoc`] (for custom tools,
	/// compaction, or configuring [`DecodeLimits`]).
	pub fn crdt_mut(&mut self) -> &mut CrdtDoc {
		&mut self.crdt
	}

	/// Write every block of `doc` into the empty shared document, making `doc`
	/// the tracked document. The first peer of a new document calls this; peers
	/// that join call [`Binding::apply_update`] or [`Binding::document`] after
	/// syncing.
	pub fn seed(&mut self, doc: &Document) -> Result<(), CollabError> {
		if self.crdt.tree().node_count() > 0 {
			return Err(CollabError::NotEmpty);
		}

		let mut alloc = NodeAlloc::standalone();
		let mut first_op = true;
		self.mirror.seed(
			&mut self.crdt,
			&mut alloc,
			doc,
			CrdtTrack::Untracked,
			&mut first_op,
		);
		self.flush_outbox();

		Ok(())
	}

	/// Build a document from the shared state, making it the tracked document.
	/// `client` seeds block id allocation as in [`Document::new`].
	pub fn document(&mut self, client: u32) -> Result<Document, CollabError> {
		self.mirror.document(&self.crdt, client)
	}

	/// Mirror a local commit of the tracked document, which `doc` must be in its
	/// state right after `commit`.
	///
	/// Returns a follow-up commit, usually empty: retyping a container can make
	/// children visible that the shared document holds but the old type did not
	/// allow. Hosts apply it like a remote change.
	pub fn apply_local(
		&mut self,
		doc: &mut Document,
		commit: &Commit,
		track: Track,
	) -> Result<Commit, CollabError> {
		if commit.is_empty() {
			return Ok(Commit::empty(doc.version()));
		}

		let mut alloc = NodeAlloc::standalone();
		let mut first_op = true;
		let retyped = self.mirror.translate(
			&mut self.crdt,
			&mut alloc,
			doc,
			commit,
			to_crdt_track(track),
			&mut first_op,
		)?;
		self.flush_outbox();

		if !retyped {
			return Ok(Commit::empty(doc.version()));
		}

		self.mirror.reveal(&self.crdt, doc)
	}

	/// Integrate an update from another peer and mirror it into `doc`, returning
	/// the commit that did so.
	///
	/// Updates may arrive in any order and more than once. An update that builds
	/// on changes not yet received waits inside the binding and is applied, with
	/// an empty commit returned for now, once they arrive.
	///
	/// Shared trees deeper than [`MAX_BLOCK_DEPTH`](crate::MAX_BLOCK_DEPTH)
	/// return [`CollabError::BlockDepthLimit`] before the model changes. The CRDT
	/// retains the update; a later update that restores the depth limit can be
	/// mirrored, or the binding can be discarded.
	pub fn apply_update(
		&mut self,
		doc: &mut Document,
		update: &[u8],
		_encoding: Encoding,
	) -> Result<Commit, CollabError> {
		self.crdt.apply_update(update)?;
		self.reconcile_pending(doc)
	}

	/// Whether updates are waiting for earlier updates that have not arrived.
	pub fn is_waiting(&self) -> bool {
		self.crdt.pending_count() > 0
	}

	/// How many items in the shared document the model hides because they break
	/// the schema: an unknown type, an invalid id, the wrong content for their
	/// type, or a parent that does not allow them.
	pub const fn rejected_blocks(&self) -> u32 {
		self.mirror.rejected_blocks()
	}

	/// The encoded version vector of the shared document, for the first step of
	/// a sync.
	pub fn state_vector(&self) -> Vec<u8> {
		self.crdt.encode_version_vector()
	}

	/// The structured [`VersionVector`] of the shared document.
	pub fn version_vector(&self) -> VersionVector {
		self.crdt.version_vector()
	}

	/// Everything the peer whose encoded version vector is `state_vector` is
	/// missing.
	pub fn encode_diff(
		&self,
		state_vector: &[u8],
		_encoding: Encoding,
	) -> Result<Vec<u8>, CollabError> {
		let vector = if state_vector.is_empty() {
			VersionVector::default()
		} else {
			canvist_crdt::decode_version_vector(state_vector, DecodeLimits::default())?
		};

		Ok(self.encode_diff_from(&vector))
	}

	/// Everything a peer at `version_vector` is missing.
	pub fn encode_diff_from(&self, version_vector: &VersionVector) -> Vec<u8> {
		self.crdt.encode_diff(version_vector)
	}

	/// The whole shared document as one deterministic columnar snapshot (`CVSN`).
	pub fn encode_state(&self, _encoding: Encoding) -> Vec<u8> {
		self.crdt.encode_snapshot()
	}

	/// Drain the updates this peer produced (local commits, undo, and redo) for
	/// broadcasting.
	pub fn take_updates(&mut self) -> Vec<Vec<u8>> {
		std::mem::take(&mut self.outbox)
	}

	/// Undo the latest local undo step, returning the commit that mirrors it.
	pub fn undo(&mut self, doc: &mut Document) -> Result<Option<Commit>, CollabError> {
		if !self.crdt.undo() {
			return Ok(None);
		}

		self.flush_outbox();
		self.reconcile_pending(doc).map(Some)
	}

	/// Redo the latest undone step, returning the commit that mirrors it.
	pub fn redo(&mut self, doc: &mut Document) -> Result<Option<Commit>, CollabError> {
		if !self.crdt.redo() {
			return Ok(None);
		}

		self.flush_outbox();
		self.reconcile_pending(doc).map(Some)
	}

	/// Whether there is a local step to undo.
	pub fn can_undo(&self) -> bool {
		self.crdt.can_undo()
	}

	/// Whether there is an undone step to redo.
	pub fn can_redo(&self) -> bool {
		self.crdt.can_redo()
	}

	/// Reclaim dead tombstone text buffers without disrupting collaborative undo.
	pub fn compact_gc(&mut self) -> usize {
		self.crdt.compact_gc()
	}

	/// Perform shallow epoch compaction to purge deleted nodes and tombstones.
	pub fn compact_epoch(&mut self) -> usize {
		self.crdt.compact_epoch()
	}

	pub(crate) const fn mirror(&self) -> &CrdtDocMirror {
		&self.mirror
	}

	fn flush_outbox(&mut self) {
		let delta = self.crdt.take_delta();

		if !delta.is_empty() {
			self.outbox.push(delta);
		}
	}

	fn reconcile_pending(&mut self, doc: &mut Document) -> Result<Commit, CollabError> {
		let mut changes = self.crdt.take_changes();

		if self.pending_full_reconcile {
			changes.full_sync = true;
		}

		if changes.is_empty() {
			return Ok(doc.transaction().commit());
		}

		match self.mirror.reconcile(&self.crdt, doc, &changes) {
			Ok(commit) => {
				self.pending_full_reconcile = false;

				Ok(commit)
			}
			Err(CollabError::BlockDepthLimit) => {
				self.pending_full_reconcile = true;

				Err(CollabError::BlockDepthLimit)
			}
			Err(error) => Err(error),
		}
	}
}

/// Concatenate two commits made one after the other on `doc`.
pub(crate) fn compose(mut first: Commit, second: Commit, doc: &Document) -> Commit {
	first.steps.extend(second.steps);
	first.inverses.extend(second.inverses);
	first.maps.extend(second.maps);
	first.touched.extend(second.touched);
	first.touched.retain(|&id| doc.contains(id));
	canvist_crdt::sort::sort_unstable(&mut first.touched);
	first.touched.dedup();
	first.structural |= second.structural;

	first.version = second.version;
	first
}

fn next_client_id() -> u64 {
	let id = RANDOM_PEER_COUNTER.fetch_add(1, Ordering::Relaxed);

	if id == 0 {
		RANDOM_PEER_COUNTER.fetch_add(1, Ordering::Relaxed)
	} else {
		id
	}
}
