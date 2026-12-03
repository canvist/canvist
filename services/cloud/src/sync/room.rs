//! One loaded document and the peers connected to it.
//!
//! A room holds the document's [`CrdtDoc`] in memory, applies updates from its
//! peers, and fans changes out to the others. Causal out-of-order updates wait
//! natively inside [`CrdtDoc`]'s pending queue until their prerequisites
//! arrive, and duplicate updates cost nothing.
//!
//! Persistence is write-behind: changes queue in memory and [`Room::persist`]
//! appends them to the store as one merged update on the next flush tick. A
//! crash loses at most one tick of changes on the server; clients still hold
//! them and send them again when they reconnect, because `canvist-sync` starts
//! every connection by exchanging version vectors.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Instant;

use canvist_crdt::AwarenessDelta;
use canvist_crdt::CrdtDoc;
use canvist_crdt::CrdtError;
use canvist_crdt::DecodeLimits;
use canvist_crdt::PeerId as CrdtPeerId;
use canvist_crdt::VersionVector;
use sha2::Digest;
use sha2::Sha256;
use tokio::sync::OnceCell;
use tokio::sync::broadcast;

use super::awareness::AwarenessTable;
use super::protocol;
use super::validate;
use super::validate::Rejected;
use crate::metering::Month;
use crate::names::DocumentKey;
use crate::store::Store;
use crate::store::StoreError;

/// A connection's id within a room.
pub type PeerId = u64;

/// Messages queued per peer before a slow peer is disconnected to resync.
/// The ring is allocated up front, about 64 bytes a slot, so it is a fixed
/// cost of every loaded room: 128 slots is 8 KiB.
const FANOUT_CAPACITY: usize = 128;
/// Pending updates merged into one stored row, at most.
const MERGE_CHUNK: usize = 64;
/// Editors named in one webhook, at most.
const MAX_EDITORS: usize = 32;
/// Bound readiness scans even when each retained update is tiny.
const MAX_RETAINED_UPDATES: usize = 128;

/// What a room sends its peers.
#[derive(Clone, Debug)]
pub enum Fanout {
	/// A direct `canvist-sync` v1 message for every peer except `from`, or for
	/// all of them when `from` is `None`.
	Message {
		/// The peer the change came from.
		from: Option<PeerId>,
		/// The encoded direct frame.
		message: axum::body::Bytes,
	},
	/// The room closed: the document was deleted.
	Closed,
}

/// Changes since the last webhook.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changes {
	/// When the first change arrived.
	pub first: Instant,
	/// When the latest change arrived.
	pub last: Instant,
	/// Who made them: token subjects, or `server`.
	pub editors: BTreeSet<Arc<str>>,
}

/// Limits a room enforces on what it accepts.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
	/// The largest update, in bytes.
	pub max_update_bytes: usize,
	/// The largest document plus retained updates, in encoded bytes, approximately.
	pub max_document_bytes: usize,
}

/// A loaded document.
pub struct Room {
	key: DocumentKey,
	state: Mutex<RoomState>,
	fanout: broadcast::Sender<Fanout>,
	loaded: OnceCell<()>,
	persisting: tokio::sync::Mutex<()>,
	closed: AtomicBool,
	next_peer: AtomicU64,
	peers: AtomicUsize,
}

impl std::fmt::Debug for Room {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("Room")
			.field("key", &self.key)
			.field("peers", &self.peers())
			.finish_non_exhaustive()
	}
}

struct RoomState {
	doc: CrdtDoc,
	/// Input charges since the last time `doc.pending_count()` drained to zero.
	/// Charging the whole batch conservatively also covers partial integration.
	retained: BTreeMap<[u8; 32], usize>,
	/// Cached sum of `retained` values for O(1) admission checks.
	retained_bytes: usize,
	awareness: AwarenessTable,
	/// Deltas not yet in the store, oldest first.
	pending: Vec<Vec<u8>>,
	/// Update rows in the store since its snapshot.
	stored_rows: usize,
	/// The newest stored sequence number.
	last_seq: i64,
	/// Approximate encoded size: the loaded state plus every delta since.
	size: usize,
	/// When the last peer left, if none are connected.
	idle_since: Option<Instant>,
	changes: Option<Changes>,
	/// The month this document was last admitted for, so sessions after
	/// the first skip the store.
	admitted: Option<Month>,
}

/// A peer's membership of a room.
#[derive(Debug)]
pub struct Membership {
	/// The peer's id in the room.
	pub peer: PeerId,
	/// The room's messages for this peer.
	pub receiver: broadcast::Receiver<Fanout>,
}

fn new_relay_doc() -> CrdtDoc {
	let mut doc = CrdtDoc::new(CrdtPeerId::new(1).expect("non-zero relay peer"));
	doc.set_decode_limits(DecodeLimits::relay_default());
	doc
}

impl Room {
	/// An empty room for `key`; call [`Room::load`] before use.
	pub fn new(key: DocumentKey) -> Self {
		let (fanout, _) = broadcast::channel(FANOUT_CAPACITY);
		Self {
			key,
			state: Mutex::new(RoomState {
				doc: new_relay_doc(),
				retained: BTreeMap::new(),
				retained_bytes: 0,
				awareness: AwarenessTable::default(),
				pending: Vec::new(),
				stored_rows: 0,
				last_seq: 0,
				size: 0,
				idle_since: Some(Instant::now()),
				changes: None,
				admitted: None,
			}),
			fanout,
			loaded: OnceCell::new(),
			persisting: tokio::sync::Mutex::new(()),
			closed: AtomicBool::new(false),
			next_peer: AtomicU64::new(1),
			peers: AtomicUsize::new(0),
		}
	}

	/// The document this room holds.
	pub fn key(&self) -> &DocumentKey {
		&self.key
	}

	fn lock(&self) -> MutexGuard<'_, RoomState> {
		// Every critical section leaves the state consistent before it can
		// panic, so a poisoned lock is still safe to use.
		self.state
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
	}

	/// Load the stored document, once. Concurrent callers wait for the same
	/// load; a failed load is retried by the next caller.
	pub async fn load(&self, store: &Store) -> Result<(), StoreError> {
		self.loaded
			.get_or_try_init(|| self.load_from(store))
			.await
			.copied()
	}

	async fn load_from(&self, store: &Store) -> Result<(), StoreError> {
		let stored = store.load(&self.key).await?;

		if stored.is_empty() {
			let mut state = self.lock();
			state.stored_rows = 0;
			state.last_seq = stored.last_seq;
			state.size = 0;
			return Ok(());
		}

		let stored_rows = stored.updates.len();
		let last_seq = stored.last_seq;
		let total_bytes = stored_byte_len(&stored);
		let key = self.key.clone();

		// Build the CRDT document without holding `self.state` and offload
		// larger snapshots to the blocking pool so Tokio workers stay responsive.
		let build_doc = move || rebuild_stored_doc(&stored, &key);

		let (doc, retained, retained_bytes) = if total_bytes >= BLOCKING_LOAD_THRESHOLD {
			tokio::task::spawn_blocking(build_doc)
				.await
				.unwrap_or_else(|_| (new_relay_doc(), BTreeMap::new(), 0))
		} else {
			build_doc()
		};

		let mut state = self.lock();
		state.doc = doc;
		state.retained = retained;
		state.retained_bytes = retained_bytes;
		state.stored_rows = stored_rows;
		state.last_seq = last_seq;
		state.size = total_bytes;
		Ok(())
	}

	/// Count a new peer in. The caller must have loaded the room.
	pub fn join(&self) -> Membership {
		let receiver = self.fanout.subscribe();
		self.peers.fetch_add(1, Ordering::SeqCst);
		self.lock().idle_since = None;
		Membership {
			peer: self.next_peer.fetch_add(1, Ordering::Relaxed),
			receiver,
		}
	}

	/// Count `peer` out and withdraw its presence.
	pub fn leave(&self, peer: PeerId) {
		let mut state = self.lock();

		if let Some(removal) = state.awareness.remove_peer(peer) {
			self.send(None, protocol::awareness(removal));
		}

		if self.peers.fetch_sub(1, Ordering::SeqCst) == 1 {
			state.idle_since = Some(Instant::now());
		}
	}

	/// Whether the document was admitted for `month`.
	pub fn is_admitted(&self, month: Month) -> bool {
		self.lock().admitted == Some(month)
	}

	/// Remember that the document was admitted for `month`.
	pub fn mark_admitted(&self, month: Month) {
		self.lock().admitted = Some(month);
	}

	/// Connected peers.
	pub fn peers(&self) -> usize {
		self.peers.load(Ordering::SeqCst)
	}

	/// Sync step 1 carrying the room's version vector.
	pub fn step1(&self) -> Vec<u8> {
		protocol::step1(&self.lock().doc.version_vector())
	}

	/// Sync step 2: what a peer with `state` is missing.
	pub fn step2(&self, state: &VersionVector) -> Vec<u8> {
		let update = self.lock().doc.encode_diff(state);
		protocol::step2(update)
	}

	/// Every peer's presence, if anyone published some.
	pub fn awareness(&self) -> Option<Vec<u8>> {
		self.lock().awareness.snapshot().map(protocol::awareness)
	}

	/// The whole document as one columnar snapshot (`CVSN`).
	pub fn encode_state(&self) -> Vec<u8> {
		self.lock().doc.encode_snapshot()
	}

	/// Apply `update` from `peer`, acting for `editor`, and broadcast what
	/// changed. Returns whether anything did.
	pub fn apply(
		&self,
		peer: Option<PeerId>,
		editor: &Arc<str>,
		update: &[u8],
		limits: Limits,
	) -> Result<bool, Rejected> {
		validate::check(update, limits.max_update_bytes)?;
		let mut state = self.lock();

		// Only hash for replay deduplication when updates are currently retained;
		// on the common in-order path `retained` is empty and no SHA-256 is needed.
		let mut fingerprint = None;

		if !state.retained.is_empty() {
			let fp: [u8; 32] = Sha256::digest(update).into();

			if state.retained.contains_key(&fp) {
				return Ok(false);
			}

			fingerprint = Some(fp);
		}

		let admitted_bytes = state
			.size
			.checked_add(state.retained_bytes)
			.and_then(|bytes| bytes.checked_add(update.len()));

		if state.retained.len() >= MAX_RETAINED_UPDATES
			|| admitted_bytes.is_none_or(|bytes| bytes > limits.max_document_bytes)
		{
			return Err(Rejected::DocumentFull);
		}

		let delta = state
			.integrate(update, fingerprint)
			.map_err(|_| Rejected::Malformed)?;

		if delta.is_empty() {
			return Ok(false);
		}

		state.size += delta.len();
		state.note_change(editor);

		if self.fanout.receiver_count() > 0 {
			// Broadcasting under the lock keeps every peer's order the same as
			// the document's.
			let encoded = protocol::update_bytes(&delta);
			self.send(peer, encoded);
		}

		state.pending.push(delta);
		Ok(true)
	}

	/// Merge `peer`'s awareness `update` and broadcast what changed to the
	/// other peers without echoing back to the sender.
	pub fn apply_awareness(&self, peer: PeerId, update: AwarenessDelta) {
		let mut state = self.lock();

		if let Some(accepted) = state.awareness.apply(peer, update) {
			self.send(Some(peer), protocol::awareness(accepted));
		}
	}

	fn send(&self, from: Option<PeerId>, message: impl Into<axum::body::Bytes>) {
		// No receivers is fine: nobody else is connected.
		let _ = self.fanout.send(Fanout::Message {
			from,
			message: message.into(),
		});
	}

	/// Mark the room closed and disconnect every peer, as when the document
	/// is deleted. A closed room never persists to the store again.
	pub fn close(&self) {
		self.closed.store(true, Ordering::Release);

		{
			let mut state = self.lock();
			state.pending.clear();
			state.changes = None;
		}

		let _ = self.fanout.send(Fanout::Closed);
	}

	/// Whether the room has been closed.
	pub fn is_closed(&self) -> bool {
		self.closed.load(Ordering::Acquire)
	}

	/// Whether the room has had no peers for at least `ttl`.
	pub fn is_idle(&self, now: Instant, ttl: std::time::Duration) -> bool {
		self.lock()
			.idle_since
			.is_some_and(|since| now.duration_since(since) >= ttl)
	}

	/// Whether changes are waiting to be persisted.
	pub fn is_dirty(&self) -> bool {
		!self.is_closed() && !self.lock().pending.is_empty()
	}

	/// The changes due for a webhook: quiet for `debounce`, or pending for
	/// `max_wait` while edits keep coming.
	pub fn take_due_changes(
		&self,
		now: Instant,
		debounce: std::time::Duration,
		max_wait: std::time::Duration,
	) -> Option<Changes> {
		if self.is_closed() {
			return None;
		}

		let mut state = self.lock();
		let due = state.changes.as_ref().is_some_and(|changes| {
			now.duration_since(changes.last) >= debounce
				|| now.duration_since(changes.first) >= max_wait
		});
		due.then(|| state.changes.take()).flatten()
	}

	/// Changes not yet reported by a webhook, regardless of debounce.
	pub fn take_changes(&self) -> Option<Changes> {
		if self.is_closed() {
			return None;
		}

		self.lock().changes.take()
	}

	/// Write queued changes to the store as one merged update, then compact
	/// once `compact_after` rows have built up, or whenever `force_compact`.
	pub async fn persist(
		&self,
		store: &Store,
		compact_after: usize,
		force_compact: bool,
	) -> Result<(), StoreError> {
		let _persisting = self.persisting.lock().await;

		if self.is_closed() {
			return Ok(());
		}

		let (pending, rows) = self.take_rows();

		if !rows.is_empty() {
			let batch: Vec<(&DocumentKey, &[u8])> =
				rows.iter().map(|row| (&self.key, row.as_slice())).collect();

			match store.append_batch(&batch).await {
				Ok(appended) => {
					if let Some(rows) = appended.get(&self.key) {
						self.record_rows(*rows);
					}
				}
				Err(error) => {
					self.requeue(pending);
					return Err(error);
				}
			}
		}

		let rows = self.lock().stored_rows;

		if rows > 0 && (force_compact || rows >= compact_after) {
			self.compact(store).await?;
		}

		Ok(())
	}

	/// Wait for any persistence in progress and hold the lock until dropped.
	pub(super) async fn lock_persisting(&self) -> tokio::sync::MutexGuard<'_, ()> {
		self.persisting.lock().await
	}

	/// Claim the room for a batched flush, unless another persist (an
	/// eviction or shutdown) holds it. The guard keeps compaction exclusive.
	pub(super) fn try_claim(&self) -> Option<tokio::sync::MutexGuard<'_, ()>> {
		self.persisting.try_lock().ok()
	}

	/// Take the queued updates, and the rows to store for them: chunks of at
	/// most [`MERGE_CHUNK`] merged into one, or the updates one by one if a
	/// chunk does not merge.
	pub(super) fn take_rows(&self) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
		let pending = std::mem::take(&mut self.lock().pending);
		let rows = pending
			.chunks(MERGE_CHUNK)
			.flat_map(|chunk| {
				if chunk.len() == 1 {
					return chunk.to_vec();
				}

				let slices: Vec<&[u8]> = chunk.iter().map(Vec::as_slice).collect();
				canvist_crdt::merge_updates(&slices, DecodeLimits::relay_default()).map_or_else(
					|error| {
						tracing::error!(document = %self.key, %error, "merging pending updates failed; storing them one by one");
						chunk.to_vec()
					},
					|merged| vec![merged],
				)
			})
			.collect();

		(pending, rows)
	}

	/// Note rows a batched flush stored.
	pub(super) fn record_rows(&self, rows: crate::store::AppendedRows) {
		let mut state = self.lock();
		state.last_seq = state.last_seq.max(rows.last_seq);
		state.stored_rows += rows.rows;
	}

	/// Update rows in the store since the last snapshot.
	pub(super) fn stored_rows(&self) -> usize {
		self.lock().stored_rows
	}

	/// Put updates that failed to store back at the front of the queue.
	pub(super) fn requeue(&self, mut updates: Vec<Vec<u8>>) {
		let mut state = self.lock();
		updates.append(&mut state.pending);
		state.pending = updates;
	}

	/// Fold the stored updates into a snapshot of the current state. The
	/// caller holds the persist claim.
	pub(super) async fn compact(&self, store: &Store) -> Result<(), StoreError> {
		if self.is_closed() {
			return Ok(());
		}

		let (snapshot, through) = {
			let state = self.lock();
			(state.doc.encode_snapshot(), state.last_seq)
		};
		store.compact(&self.key, &snapshot, through).await?;
		let mut state = self.lock();
		state.stored_rows = 0;
		state.size = snapshot.len() + state.pending.iter().map(Vec::len).sum::<usize>();
		Ok(())
	}
}

impl RoomState {
	/// Apply `bytes` into `self.doc` and return the delta that integrated (or
	/// empty if nothing changed / everything is waiting on causal prerequisites).
	fn integrate(
		&mut self,
		bytes: &[u8],
		fingerprint: Option<[u8; 32]>,
	) -> Result<Vec<u8>, CrdtError> {
		let had_pending = self.doc.pending_count() > 0;
		let before = had_pending.then(|| self.doc.version_vector());
		let summary = self.doc.apply_update(bytes)?;
		self.sync_retained(self.doc.pending_count() > 0, bytes, fingerprint);

		if !summary.changed {
			return Ok(Vec::new());
		}

		if let Some(before_vv) = before {
			return Ok(self.doc.encode_diff(&before_vv));
		}

		Ok(bytes.to_vec())
	}

	/// Track or clear retained bytes depending on whether anything stays pending.
	fn sync_retained(&mut self, pending: bool, bytes: &[u8], fingerprint: Option<[u8; 32]>) {
		if pending {
			let fp = fingerprint.unwrap_or_else(|| Sha256::digest(bytes).into());

			if self.retained.insert(fp, bytes.len()).is_none() {
				self.retained_bytes += bytes.len();
			}

			return;
		}

		if !self.retained.is_empty() {
			self.retained.clear();
			self.retained_bytes = 0;
		}
	}

	fn note_change(&mut self, editor: &Arc<str>) {
		let now = Instant::now();
		let changes = self.changes.get_or_insert_with(|| {
			Changes {
				first: now,
				last: now,
				editors: BTreeSet::new(),
			}
		});
		changes.last = now;

		if changes.editors.len() < MAX_EDITORS && !changes.editors.contains(editor) {
			changes.editors.insert(editor.clone());
		}
	}
}

const BLOCKING_LOAD_THRESHOLD: usize = 16 * 1024;

fn stored_byte_len(stored: &crate::store::StoredDocument) -> usize {
	stored.snapshot.as_ref().map_or(0, Vec::len)
		+ stored.updates.iter().map(Vec::len).sum::<usize>()
}

fn rebuild_stored_doc(
	stored: &crate::store::StoredDocument,
	key: &DocumentKey,
) -> (CrdtDoc, BTreeMap<[u8; 32], usize>, usize) {
	let mut doc = new_relay_doc();
	let mut retained = BTreeMap::new();
	let mut retained_bytes = 0usize;

	for bytes in stored.snapshot.iter().chain(&stored.updates) {
		if let Err(error) = doc.apply_update(bytes) {
			tracing::error!(
				document = %key,
				%error,
				"skipping a stored update that does not decode"
			);
			continue;
		}

		if doc.pending_count() > 0 {
			let fp: [u8; 32] = Sha256::digest(bytes).into();

			if retained.insert(fp, bytes.len()).is_none() {
				retained_bytes += bytes.len();
			}
		} else if !retained.is_empty() {
			retained.clear();
			retained_bytes = 0;
		}
	}

	(doc, retained, retained_bytes)
}

#[cfg(test)]
mod tests {
	use canvist_crdt::NodeId;
	use canvist_crdt::PropKey;
	use canvist_crdt::Track;
	use canvist_crdt::Value;

	use super::*;
	use crate::names::DocumentName;
	use crate::names::Environment;
	use crate::names::ProjectId;

	const KIND_DOC_BLOCK: u16 = 100;
	const SLOT_BLOCK_TYPE: u16 = 101;
	const LIMITS: Limits = Limits {
		max_update_bytes: 1 << 20,
		max_document_bytes: 16 << 20,
	};

	fn room() -> Room {
		Room::new(DocumentKey {
			project: ProjectId::new("prj_test"),
			environment: Environment::parse("test").expect("environment"),
			name: DocumentName::parse("test").expect("name"),
		})
	}

	fn doc(peer: u64) -> CrdtDoc {
		CrdtDoc::new(CrdtPeerId::new(peer).expect("peer"))
	}

	fn create_block(source: &mut CrdtDoc, text: &str) -> (NodeId, Vec<u8>) {
		let block = source.insert_node(
			NodeId::ROOT,
			usize::MAX,
			KIND_DOC_BLOCK,
			Some(text),
			Track::Untracked,
		);
		source.set_prop(
			block,
			PropKey::Slot(SLOT_BLOCK_TYPE),
			Value::Str("paragraph".to_owned()),
			Track::Untracked,
		);
		(block, source.take_delta())
	}

	fn append_text(source: &mut CrdtDoc, block: NodeId, text: &str) -> Vec<u8> {
		let end = source.block_text(block).map_or(0, |s| s.len());
		source.insert_text(block, end, text, Track::Untracked);
		source.take_delta()
	}

	fn apply(room: &Room, update: &[u8], limits: Limits) -> Result<bool, Rejected> {
		room.apply(None, &Arc::from("writer"), update, limits)
	}

	#[test]
	fn held_updates_count_toward_the_document_limit() {
		let mut source = doc(1);
		let (block, _first) = create_block(&mut source, "a");
		let second = append_text(&mut source, block, "b");
		let third = append_text(&mut source, block, "c");
		let room = room();
		let limits = Limits {
			max_document_bytes: second.len() + third.len() - 1,
			..LIMITS
		};

		assert_eq!(apply(&room, &second, limits), Ok(false));
		assert_eq!(apply(&room, &third, limits), Err(Rejected::DocumentFull));
		assert!(!room.is_dirty());
		assert_eq!(room.lock().doc.tree().children(NodeId::ROOT).count(), 0);
	}

	#[test]
	fn repeated_held_updates_leave_room_for_their_prerequisite() {
		let mut source = doc(1);
		let (block, first) = create_block(&mut source, "hello");
		let second = append_text(&mut source, block, " world");
		let room = room();
		let limits = Limits {
			max_document_bytes: first.len() + second.len(),
			..LIMITS
		};

		for _ in 0..512 {
			assert_eq!(apply(&room, &second, limits), Ok(false));
		}

		assert_eq!(room.lock().retained.len(), 1);
		assert_eq!(apply(&room, &first, limits), Ok(true));
		assert_eq!(
			room.lock().doc.block_text(block).as_deref(),
			Some("hello world")
		);
		assert_eq!(room.lock().doc.pending_count(), 0);
		assert!(room.lock().retained.is_empty());

		let third = append_text(&mut source, block, "!");
		let limits = Limits {
			max_document_bytes: room.lock().size + third.len(),
			..LIMITS
		};
		assert_eq!(apply(&room, &third, limits), Ok(true));
		assert_eq!(
			room.lock().doc.block_text(block).as_deref(),
			Some("hello world!")
		);
	}

	#[test]
	fn cross_peer_pending_updates_count_toward_the_document_limit() {
		let mut alice = doc(1);
		let (block, first) = create_block(&mut alice, "a");
		let mut bob = doc(2);
		bob.apply_update(&first).expect("applies");
		let second = append_text(&mut bob, block, "b");
		let third = append_text(&mut bob, block, "c");
		let room = room();
		let limits = Limits {
			max_document_bytes: second.len() + third.len() - 1,
			..LIMITS
		};

		assert_eq!(apply(&room, &second, limits), Ok(false));
		assert!(room.lock().doc.pending_count() > 0);
		assert_eq!(apply(&room, &third, limits), Err(Rejected::DocumentFull));

		assert_eq!(apply(&room, &first, LIMITS), Ok(true));
		assert!(room.lock().retained.is_empty());
		assert_eq!(room.lock().doc.pending_count(), 0);
		assert_eq!(apply(&room, &third, LIMITS), Ok(true));
		assert_eq!(room.lock().doc.block_text(block).as_deref(), Some("abc"));
	}

	#[test]
	fn tiny_updates_hit_the_room_count_limit_even_across_peers() {
		let mut source = doc(1);
		let (block, _first) = create_block(&mut source, "x");
		let room = room();
		let editor = Arc::from("writer");
		let mut replay = Vec::new();

		for index in 0..MAX_RETAINED_UPDATES + 10 {
			let update = append_text(&mut source, block, "y");
			let expected = if index < MAX_RETAINED_UPDATES {
				Ok(false)
			} else {
				Err(Rejected::DocumentFull)
			};
			assert_eq!(
				room.apply(Some(index as u64), &editor, &update, LIMITS),
				expected
			);

			if index == 0 {
				replay = update;
			}
		}

		assert_eq!(apply(&room, &replay, LIMITS), Ok(false));
		assert_eq!(room.lock().retained.len(), MAX_RETAINED_UPDATES);
		assert!(!room.is_dirty());
	}

	#[test]
	fn delete_only_updates_wait_with_a_charge_and_release_it() {
		let mut source = doc(1);
		let (block, first) = create_block(&mut source, "gone");
		source.set_deleted(block, true, Track::Untracked);
		let deletion = source.take_delta();
		let room = room();

		for _ in 0..512 {
			assert_eq!(apply(&room, &deletion, LIMITS), Ok(false));
		}

		assert_eq!(room.lock().retained.len(), 1);
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));
		assert!(room.lock().retained.is_empty());
		assert_eq!(room.lock().doc.pending_count(), 0);
		assert_eq!(room.lock().doc.tree().children(NodeId::ROOT).count(), 0);
	}

	#[test]
	fn a_partially_integrated_update_keeps_its_charge() {
		let mut alice = doc(1);
		let (block, first) = create_block(&mut alice, "hello");
		let mut bob = doc(2);
		bob.apply_update(&first).expect("applies");
		let orphan = append_text(&mut bob, block, " world");
		let mut carol = doc(3);
		let (_, ready) = create_block(&mut carol, "carol");
		let mixed = canvist_crdt::merge_updates(&[&orphan, &ready], DecodeLimits::relay_default())
			.expect("merges");
		let room = room();

		assert_eq!(apply(&room, &mixed, LIMITS), Ok(true));
		assert_eq!(
			room.lock().retained.values().copied().sum::<usize>(),
			mixed.len()
		);
		assert!(room.lock().doc.pending_count() > 0);
		assert_eq!(apply(&room, &mixed, LIMITS), Ok(false));
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));
		assert!(room.lock().retained.is_empty());
		assert_eq!(room.lock().doc.pending_count(), 0);
		assert_eq!(
			room.lock().doc.block_text(block).as_deref(),
			Some("hello world")
		);
	}
}
