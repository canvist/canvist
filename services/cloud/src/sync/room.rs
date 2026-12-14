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

use axum::body::Bytes;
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
/// Sized to match `hocuspocus::OUTBOX` (`1,024`) so multi-agent bursts do not
/// trigger lag-disconnect storms on slower subscribers.
const FANOUT_CAPACITY: usize = 1_024;
/// Pending updates merged into one stored row, at most.
const MERGE_CHUNK: usize = 64;
/// Editors named in one webhook, at most.
const MAX_EDITORS: usize = 32;
/// Bound readiness scans even when each retained update is tiny, while giving
/// concurrent multi-agent swarms 8× more out-of-order headroom.
const MAX_RETAINED_UPDATES: usize = 1_024;
/// Peer table threshold above which compaction runs `compact_epoch()` even with
/// connected peers so ephemeral agent churn never hits `DecodeLimits::max_peers`.
const EPOCH_COMPACT_PEER_THRESHOLD: usize = 50_000;

/// What a room sends its peers.
#[derive(Clone, Debug)]
pub enum Fanout {
	/// A direct `canvist-sync` v1 message for every peer except `from`, or for
	/// all of them when `from` is `None`.
	Message {
		/// The peer the change came from.
		from: Option<PeerId>,
		/// The encoded direct frame.
		message: Bytes,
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

/// What one flush tick should do with a room, decided under a single state lock.
pub(super) enum TickAction {
	/// The room is idle past TTL or unwritten with no peers; evict it.
	Evict,
	/// The room stays loaded; flush if dirty and notify due webhook changes.
	Active {
		dirty: bool,
		due_changes: Option<Box<Changes>>,
	},
}

/// A loaded document.
pub struct Room {
	key: DocumentKey,
	state: Mutex<RoomState>,
	fanout: broadcast::Sender<Fanout>,
	loaded: OnceCell<()>,
	persisting: tokio::sync::Mutex<()>,
	closed: AtomicBool,
	needs_tick: AtomicBool,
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

#[derive(Default)]
enum AwarenessCache {
	#[default]
	Uncached,
	Empty,
	Encoded(Bytes),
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
	pending: Vec<Bytes>,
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
	/// Cached encoded `SyncStep1` frame invalidated on document mutation.
	cached_step1: Option<Bytes>,
	/// Cached encoded full `SyncStep2` snapshot for empty/stale joiners.
	cached_full_step2: Option<Bytes>,
	/// Cached encoded awareness snapshot invalidated on presence mutation.
	cached_awareness: AwarenessCache,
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
				cached_step1: None,
				cached_full_step2: None,
				cached_awareness: AwarenessCache::Uncached,
			}),
			fanout,
			loaded: OnceCell::new(),
			persisting: tokio::sync::Mutex::new(()),
			closed: AtomicBool::new(false),
			needs_tick: AtomicBool::new(true),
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
		let removal = {
			let mut state = self.lock();
			let removal = state.awareness.remove_peer(peer);

			if removal.is_some() {
				state.cached_awareness = AwarenessCache::Uncached;
			}

			if self.peers.fetch_sub(1, Ordering::SeqCst) == 1 {
				state.idle_since = Some(Instant::now());
				self.needs_tick.store(true, Ordering::Release);
			}

			removal
		};

		if let Some(removal) = removal {
			self.send(None, protocol::awareness(removal));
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

	/// Sync step 1 carrying the room's version vector, cached across concurrent
	/// joiners until the document changes.
	pub fn step1(&self) -> Bytes {
		let mut state = self.lock();

		if let Some(cached) = &state.cached_step1 {
			return cached.clone();
		}

		let encoded = Bytes::from(protocol::step1(&state.doc.version_vector()));
		state.cached_step1 = Some(encoded.clone());
		encoded
	}

	/// Sync step 2: what a peer with `remote` is missing. Empty or pre-epoch
	/// joiners share a cached full snapshot frame zero-copy.
	pub fn step2(&self, remote: &VersionVector) -> Bytes {
		let mut state = self.lock();

		if remote.is_empty() || remote.epoch < state.doc.epoch() {
			if let Some(cached) = &state.cached_full_step2 {
				return cached.clone();
			}

			let encoded = Bytes::from(protocol::step2(state.doc.encode_snapshot()));
			state.cached_full_step2 = Some(encoded.clone());
			return encoded;
		}

		Bytes::from(protocol::step2(state.doc.encode_diff(remote)))
	}

	/// Async variant of [`Self::step2`] that serves cache hits and small documents
	/// inline while offloading multi-kilobyte snapshot/diff encoding to the
	/// blocking pool so Tokio workers stay responsive.
	pub async fn step2_async(self: &Arc<Self>, remote: VersionVector) -> Bytes {
		{
			let mut state = self.lock();
			let full_snapshot = remote.is_empty() || remote.epoch < state.doc.epoch();

			if full_snapshot && let Some(cached) = &state.cached_full_step2 {
				return cached.clone();
			}

			if state.size < BLOCKING_LOAD_THRESHOLD {
				if full_snapshot {
					let encoded = Bytes::from(protocol::step2(state.doc.encode_snapshot()));
					state.cached_full_step2 = Some(encoded.clone());
					return encoded;
				}

				return Bytes::from(protocol::step2(state.doc.encode_diff(&remote)));
			}
		}

		let room = Arc::clone(self);
		tokio::task::spawn_blocking(move || room.step2(&remote))
			.await
			.unwrap_or_else(|_| self.step2(&VersionVector::default()))
	}

	/// Active peer presence snapshot, cached across concurrent joiners until
	/// awareness changes.
	pub fn awareness(&self) -> Option<Bytes> {
		let mut state = self.lock();

		match &state.cached_awareness {
			AwarenessCache::Encoded(cached) => return Some(cached.clone()),
			AwarenessCache::Empty => return None,
			AwarenessCache::Uncached => {}
		}

		let encoded = state
			.awareness
			.snapshot()
			.map(|delta| Bytes::from(protocol::awareness(delta)));
		state.cached_awareness = match &encoded {
			Some(bytes) => AwarenessCache::Encoded(bytes.clone()),
			None => AwarenessCache::Empty,
		};
		encoded
	}

	/// The whole document as one columnar snapshot (`CVSN`).
	pub fn encode_state(&self) -> Vec<u8> {
		self.lock().doc.encode_snapshot()
	}

	/// Async variant of [`Self::encode_state`] that offloads large snapshots
	/// (`>= 16 KiB`) to the blocking pool.
	pub async fn encode_state_async(self: &Arc<Self>) -> Vec<u8> {
		let size = self.lock().size;

		if size < BLOCKING_LOAD_THRESHOLD {
			return self.encode_state();
		}

		let room = Arc::clone(self);
		tokio::task::spawn_blocking(move || room.encode_state())
			.await
			.unwrap_or_else(|_| self.encode_state())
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

		let Some(delta) = state.admit_and_integrate(update, limits)? else {
			return Ok(false);
		};

		state.size += delta.len();
		state.invalidate_doc_caches();
		state.note_change(editor);

		if self.fanout.receiver_count() > 0 {
			// Broadcasting under the lock keeps every peer's order the same as
			// the document's.
			let encoded = protocol::update_bytes(&delta);
			self.send(peer, encoded);
		}

		state.pending.push(Bytes::from(delta));
		self.needs_tick.store(true, Ordering::Release);
		Ok(true)
	}

	/// Merge `peer`'s awareness `update` and broadcast what changed to the
	/// other peers without holding the document mutex during fanout.
	pub fn apply_awareness(&self, peer: PeerId, update: AwarenessDelta) {
		let accepted = {
			let mut state = self.lock();
			let accepted = state.awareness.apply(peer, update);

			if accepted.is_some() {
				state.cached_awareness = AwarenessCache::Uncached;
			}

			accepted
		};

		if let Some(accepted) = accepted {
			self.send(Some(peer), protocol::awareness(accepted));
		}
	}

	fn send(&self, from: Option<PeerId>, message: impl Into<Bytes>) {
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

	/// Fast lock-free check for whether the flush loop needs to inspect this
	/// room on the current tick. Clean rooms with active peers return `false`
	/// without acquiring `self.state`.
	pub(super) fn needs_tick(&self) -> bool {
		self.needs_tick.load(Ordering::Acquire) || self.peers.load(Ordering::Acquire) == 0
	}

	/// Whether the room has had no peers for at least `ttl`.
	pub fn is_idle(&self, now: Instant, ttl: std::time::Duration) -> bool {
		self.lock()
			.idle_since
			.is_some_and(|since| now.duration_since(since) >= ttl)
	}

	/// Whether the room has never held content: nothing is stored, nothing is
	/// pending or held, and the document is empty.
	pub fn is_unwritten(&self) -> bool {
		let state = self.lock();
		state.stored_rows == 0
			&& state.pending.is_empty()
			&& state.retained.is_empty()
			&& state.size == 0
	}

	/// Whether no peer is connected and the room has never held content, so
	/// unloading it loses nothing.
	pub fn is_evictable_unwritten(&self) -> bool {
		let state = self.lock();
		self.peers.load(Ordering::SeqCst) == 0
			&& state.stored_rows == 0
			&& state.pending.is_empty()
			&& state.retained.is_empty()
			&& state.size == 0
	}

	/// Whether changes are waiting to be persisted.
	pub fn is_dirty(&self) -> bool {
		!self.is_closed() && !self.lock().pending.is_empty()
	}

	/// Inspect idle eviction, dirty state, and due webhook changes under one
	/// room mutex acquisition per flush tick.
	pub(super) fn inspect_tick(
		&self,
		now: Instant,
		idle_ttl: std::time::Duration,
		webhook_debounce: std::time::Duration,
		webhook_max_wait: std::time::Duration,
	) -> TickAction {
		if !self.needs_tick() {
			return TickAction::Active {
				dirty: false,
				due_changes: None,
			};
		}

		let mut state = self.lock();
		let peers = self.peers.load(Ordering::SeqCst);
		let idle = state
			.idle_since
			.is_some_and(|since| now.duration_since(since) >= idle_ttl);
		let evictable_unwritten = peers == 0
			&& state.stored_rows == 0
			&& state.pending.is_empty()
			&& state.retained.is_empty()
			&& state.size == 0;

		if idle || evictable_unwritten {
			return TickAction::Evict;
		}

		if self.is_closed() {
			return TickAction::Active {
				dirty: false,
				due_changes: None,
			};
		}

		let dirty = !state.pending.is_empty();
		let due_changes = state
			.changes
			.as_ref()
			.is_some_and(|changes| {
				now.duration_since(changes.last) >= webhook_debounce
					|| now.duration_since(changes.first) >= webhook_max_wait
			})
			.then(|| state.changes.take().map(Box::new))
			.flatten();

		// Clear while holding `state` so any concurrent `apply`/`leave`/`requeue`
		// is serialized after this store and will re-arm `needs_tick`.
		if peers > 0 && state.idle_since.is_none() && !dirty && state.changes.is_none() {
			self.needs_tick.store(false, Ordering::Release);
		}

		TickAction::Active { dirty, due_changes }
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
		self: &Arc<Self>,
		store: &Store,
		compact_after: usize,
		force_compact: bool,
	) -> Result<(), StoreError> {
		let _persisting = self.persisting.lock().await;

		if self.is_closed() {
			return Ok(());
		}

		let (pending, rows) = self.take_rows_async().await;

		if !rows.is_empty() {
			let batch: Vec<(&DocumentKey, &[u8])> =
				rows.iter().map(|row| (&self.key, row.as_ref())).collect();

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
	/// chunk does not merge. Single-update chunks share the same [`Bytes`]
	/// buffer without copying bytes.
	#[cfg(test)]
	pub(super) fn take_rows(&self) -> (Vec<Bytes>, Vec<Bytes>) {
		let pending = std::mem::take(&mut self.lock().pending);
		merge_pending_rows(&self.key, pending)
	}

	/// Async variant of [`Self::take_rows`] that offloads large multi-update
	/// merges to the blocking pool so Tokio workers stay responsive.
	pub(super) async fn take_rows_async(&self) -> (Vec<Bytes>, Vec<Bytes>) {
		let pending = std::mem::take(&mut self.lock().pending);

		if pending.len() <= 1 {
			let rows = pending.clone();

			return (pending, rows);
		}

		let total_bytes: usize = pending.iter().map(Bytes::len).sum();

		if pending.len() < MERGE_CHUNK && total_bytes < BLOCKING_LOAD_THRESHOLD {
			return merge_pending_rows(&self.key, pending);
		}

		let key = self.key.clone();
		tokio::task::spawn_blocking(move || merge_pending_rows(&key, pending))
			.await
			.unwrap_or_default()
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
	pub(super) fn requeue(&self, mut updates: Vec<Bytes>) {
		let mut state = self.lock();
		updates.append(&mut state.pending);
		state.pending = updates;

		if !state.pending.is_empty() {
			self.needs_tick.store(true, Ordering::Release);
		}
	}

	fn compact_and_encode(&self) -> (Vec<u8>, i64) {
		let mut state = self.lock();
		state.compact_in_memory(self.peers() == 0);
		let snapshot = state.doc.encode_snapshot();
		// Populate the full SyncStep2 cache from the freshly encoded snapshot so
		// the next joining peer reuses it zero-copy instead of re-encoding.
		state.cached_full_step2 = Some(protocol::step2_bytes(&snapshot));
		(snapshot, state.last_seq)
	}

	/// Fold the stored updates into a snapshot of the current state. The
	/// caller holds the persist claim.
	///
	/// Reclaims dead text bytes via live-safe `compact_gc()`, and runs full
	/// `compact_epoch()` (pruning dead ephemeral peer IDs from `PeerTable` and
	/// `VersionVector`) when no peers are connected or when ephemeral churn
	/// crosses [`EPOCH_COMPACT_PEER_THRESHOLD`]. Large documents offload
	/// compaction and snapshot encoding to the blocking pool.
	pub(super) async fn compact(self: &Arc<Self>, store: &Store) -> Result<(), StoreError> {
		if self.is_closed() {
			return Ok(());
		}

		let size = self.lock().size;
		let (snapshot, through) = if size >= BLOCKING_LOAD_THRESHOLD {
			let room = Arc::clone(self);
			tokio::task::spawn_blocking(move || room.compact_and_encode())
				.await
				.unwrap_or_else(|_| self.compact_and_encode())
		} else {
			self.compact_and_encode()
		};
		store.compact(&self.key, &snapshot, through).await?;
		let mut state = self.lock();
		state.stored_rows = 0;
		state.size = snapshot.len() + state.pending.iter().map(Bytes::len).sum::<usize>();
		Ok(())
	}
}

impl RoomState {
	fn invalidate_doc_caches(&mut self) {
		self.cached_step1 = None;
		self.cached_full_step2 = None;
	}

	fn compact_in_memory(&mut self, room_is_idle: bool) {
		if room_is_idle || self.doc.peer_count() > EPOCH_COMPACT_PEER_THRESHOLD {
			self.doc.compact_epoch();
			self.invalidate_doc_caches();
		} else if self.doc.compact_gc() > 0 {
			self.invalidate_doc_caches();
		}
	}

	fn admit_and_integrate(
		&mut self,
		update: &[u8],
		limits: Limits,
	) -> Result<Option<Vec<u8>>, Rejected> {
		// Only hash for replay deduplication when updates are currently retained;
		// on the common in-order path `retained` is empty and no SHA-256 is needed.
		let mut fingerprint = None;

		if !self.retained.is_empty() {
			let fp: [u8; 32] = Sha256::digest(update).into();

			if self.retained.contains_key(&fp) {
				return Ok(None);
			}

			fingerprint = Some(fp);
		}

		let admitted_bytes = self
			.size
			.checked_add(self.retained_bytes)
			.and_then(|bytes| bytes.checked_add(update.len()));
		let at_bound = self.retained.len() >= MAX_RETAINED_UPDATES
			|| admitted_bytes.is_none_or(|bytes| bytes > limits.max_document_bytes);

		if at_bound {
			// Retained charges cover updates that are still waiting, never the
			// document itself. An update that fits the document without them
			// drops the queue, so one peer's operation that never integrates
			// cannot lock the room; clients resend what was dropped on their
			// next sync exchange.
			let fits_document = self
				.size
				.checked_add(update.len())
				.is_some_and(|bytes| bytes <= limits.max_document_bytes);

			if !fits_document {
				return Err(Rejected::DocumentFull);
			}

			self.doc.discard_pending();
			self.retained.clear();
			self.retained_bytes = 0;
		}

		let delta = self
			.integrate(update, fingerprint)
			.map_err(|_| Rejected::Malformed)?;

		Ok((!delta.is_empty()).then_some(delta))
	}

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

fn merge_pending_rows(key: &DocumentKey, pending: Vec<Bytes>) -> (Vec<Bytes>, Vec<Bytes>) {
	if pending.len() <= 1 {
		let rows = pending.clone();

		return (pending, rows);
	}

	let rows = pending
		.chunks(MERGE_CHUNK)
		.flat_map(|chunk| {
			if chunk.len() == 1 {
				return vec![chunk[0].clone()];
			}

			let slices: Vec<&[u8]> = chunk.iter().map(Bytes::as_ref).collect();
			canvist_crdt::merge_updates(&slices, DecodeLimits::relay_default()).map_or_else(
				|error| {
					tracing::error!(document = %key, %error, "merging pending updates failed; storing them one by one");
					chunk.to_vec()
				},
				|merged| vec![Bytes::from(merged)],
			)
		})
		.collect();

	(pending, rows)
}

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
	fn a_byte_bound_drops_the_queue_for_an_update_that_fits_the_document() {
		let mut source = doc(1);
		let (block, first) = create_block(&mut source, "a");
		let second = append_text(&mut source, block, "b");
		let third = append_text(&mut source, block, "c");
		let room = room();
		let limits = Limits {
			max_document_bytes: second.len() + third.len() - 1,
			..LIMITS
		};

		// `second` waits for its prerequisite and is charged while it waits.
		assert_eq!(apply(&room, &second, limits), Ok(false));
		assert!(room.lock().doc.pending_count() > 0);

		// The charge pushes `third` over the byte bound, but `third` fits the
		// document by itself, so the room drops the waiting charge and admits
		// it: `third` then waits in the freshly emptied queue.
		assert_eq!(apply(&room, &third, limits), Ok(false));
		assert_eq!(room.lock().doc.pending_count(), 1);
		assert_eq!(room.lock().retained.len(), 1);

		// `first` integrates what it can; the resent `second` is applied
		// rather than dropped as a duplicate, and both edits then converge.
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));
		assert_eq!(room.lock().doc.block_text(block).as_deref(), Some("a"));
		assert_eq!(apply(&room, &second, LIMITS), Ok(true));
		assert_eq!(apply(&room, &third, LIMITS), Ok(false));
		assert_eq!(room.lock().doc.block_text(block).as_deref(), Some("abc"));
		assert_eq!(room.lock().doc.pending_count(), 0);
		assert!(room.lock().retained.is_empty());
	}

	#[test]
	fn a_document_that_is_itself_full_still_refuses_updates() {
		let mut source = doc(1);
		let (block, first) = create_block(&mut source, "a");
		let second = append_text(&mut source, block, "b");
		let room = room();

		// A waiting operation is charged against the room.
		assert_eq!(apply(&room, &second, LIMITS), Ok(false));
		assert_eq!(room.lock().retained.len(), 1);

		// `first` integrates and drains the charge, but the document itself is
		// now full: an update that does not fit the document by itself is
		// still refused, charges or not.
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));
		assert!(room.lock().retained.is_empty());
		let limits = Limits {
			max_document_bytes: room.lock().size + second.len() - 1,
			..LIMITS
		};
		assert_eq!(apply(&room, &second, limits), Err(Rejected::DocumentFull));

		// The document still has room for an update that fits.
		let third = append_text(&mut source, block, "c");
		let limits = Limits {
			max_document_bytes: room.lock().size + third.len(),
			..LIMITS
		};
		assert_eq!(apply(&room, &third, limits), Ok(true));
		assert_eq!(room.lock().doc.block_text(block).as_deref(), Some("abc"));
	}

	#[test]
	fn a_growing_waiting_set_stays_charged_within_the_bounds() {
		// Four withheld block creations leave the room's document empty, so
		// updates on those blocks wait; `first_z` is later delivered inside a
		// swap update that also carries a new waiting operation.
		let mut source = doc(1);
		let (block_x, first_x) = create_block(&mut source, "x");
		let (block_y, first_y) = create_block(&mut source, "y");
		let (block_z, first_z) = create_block(&mut source, "z");
		let (block_w, first_w) = create_block(&mut source, "w");
		let mut writer = doc(2);
		writer.apply_update(&first_x).expect("applies");
		let big_x = append_text(&mut writer, block_x, &"A".repeat(2_000));
		writer.apply_update(&first_y).expect("applies");
		let small_y = append_text(&mut writer, block_y, "s");
		writer.apply_update(&first_z).expect("applies");
		let small_z = append_text(&mut writer, block_z, "t");
		writer.apply_update(&first_w).expect("applies");
		let big_w = append_text(&mut writer, block_w, &"B".repeat(2_000));
		let big_x2 = append_text(&mut writer, block_x, &"C".repeat(1_000));
		let swap = canvist_crdt::merge_updates(&[&first_z, &big_w], DecodeLimits::relay_default())
			.expect("merges");

		let room = room();
		let mut charged = 0usize;

		// A small waiting operation is charged by its own bytes.
		assert_eq!(apply(&room, &small_y, LIMITS), Ok(false));
		charged += small_y.len();
		// A large waiting operation is charged too.
		assert_eq!(apply(&room, &big_x, LIMITS), Ok(false));
		charged += big_x.len();
		// Integrating one small waiting operation does not release the charge
		// of the large operation that still waits.
		assert_eq!(apply(&room, &first_y, LIMITS), Ok(true));
		charged += first_y.len();
		assert_eq!(room.lock().doc.pending_count(), 1);
		assert_eq!(room.lock().retained_bytes, charged);
		let state = room.lock();
		assert!(state.retained.len() <= MAX_RETAINED_UPDATES);
		assert!(state.size + state.retained_bytes <= LIMITS.max_document_bytes);
		drop(state);

		// Another small waiting operation and a second large one.
		assert_eq!(apply(&room, &small_z, LIMITS), Ok(false));
		charged += small_z.len();
		assert_eq!(apply(&room, &big_x2, LIMITS), Ok(false));
		charged += big_x2.len();
		// The swap integrates one small waiting operation and adds one large
		// waiting operation, and it is charged by its own bytes all the same.
		assert_eq!(apply(&room, &swap, LIMITS), Ok(true));
		charged += swap.len();
		assert_eq!(room.lock().doc.pending_count(), 3);

		let state = room.lock();
		assert_eq!(state.retained_bytes, charged);
		assert_eq!(state.retained.len(), 6);
		// The charges never exceed the room's two bounds.
		assert!(state.retained.len() <= MAX_RETAINED_UPDATES);
		assert!(state.size + state.retained_bytes <= LIMITS.max_document_bytes);
		drop(state);

		// Delivering the remaining prerequisites drains the queue and
		// releases every charge.
		assert_eq!(apply(&room, &first_x, LIMITS), Ok(true));
		assert_eq!(apply(&room, &first_w, LIMITS), Ok(true));
		assert_eq!(room.lock().doc.pending_count(), 0);
		assert!(room.lock().retained.is_empty());
		assert_eq!(room.lock().retained_bytes, 0);
	}

	#[test]
	fn honest_updates_are_admitted_past_the_retained_bound() {
		let mut attacker = doc(1);
		let (block, _first) = create_block(&mut attacker, "a");
		let orphan = append_text(&mut attacker, block, "b");
		let room = room();

		// One operation whose prerequisite is never sent parks in the pending
		// queue, and the room charges every later update while it waits.
		assert_eq!(apply(&room, &orphan, LIMITS), Ok(false));
		assert!(room.lock().doc.pending_count() > 0);

		// Honest in-order edits that integrate at once must all be admitted,
		// and the room's charges must stay within its two bounds throughout.
		let mut honest = doc(2);
		for _ in 0..MAX_RETAINED_UPDATES + 10 {
			let (_, update) = create_block(&mut honest, "edit");
			assert_eq!(apply(&room, &update, LIMITS), Ok(true));

			let state = room.lock();
			assert!(state.retained.len() <= MAX_RETAINED_UPDATES);
			assert!(state.size + state.retained_bytes <= LIMITS.max_document_bytes);
		}

		// The room keeps admitting afterwards, and every honest edit is intact.
		let (_, update) = create_block(&mut honest, "after");
		assert_eq!(apply(&room, &update, LIMITS), Ok(true));
		assert_eq!(
			room.lock().doc.tree().children(NodeId::ROOT).count(),
			MAX_RETAINED_UPDATES + 11
		);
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

		// Another peer's waiting update is charged against the room.
		assert_eq!(apply(&room, &second, limits), Ok(false));
		assert!(room.lock().doc.pending_count() > 0);

		// The charge pushes `third` over the byte bound, but `third` fits the
		// document by itself, so the room drops the queue and its charges and
		// admits it; `third` then waits in the emptied queue.
		assert_eq!(apply(&room, &third, limits), Ok(false));
		assert_eq!(room.lock().doc.pending_count(), 1);
		assert_eq!(room.lock().retained.len(), 1);

		// The dropped update comes back and everything converges.
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));
		assert_eq!(room.lock().doc.block_text(block).as_deref(), Some("a"));
		assert_eq!(apply(&room, &second, LIMITS), Ok(true));
		assert_eq!(apply(&room, &third, LIMITS), Ok(false));
		assert!(room.lock().retained.is_empty());
		assert_eq!(room.lock().doc.pending_count(), 0);
		assert_eq!(room.lock().doc.block_text(block).as_deref(), Some("abc"));
	}

	#[test]
	fn tiny_updates_at_the_count_bound_drop_the_queue_and_keep_admitting() {
		let mut source = doc(1);
		let (block, _first) = create_block(&mut source, "x");
		let room = room();
		let editor = Arc::from("writer");
		let mut replay = Vec::new();

		for index in 0..MAX_RETAINED_UPDATES + 10 {
			let update = append_text(&mut source, block, "y");
			assert_eq!(
				room.apply(Some(index as u64), &editor, &update, LIMITS),
				Ok(false)
			);

			let state = room.lock();
			assert!(state.retained.len() <= MAX_RETAINED_UPDATES);
			assert!(state.size + state.retained_bytes <= LIMITS.max_document_bytes);

			if index == 0 {
				replay = update;
			}
		}

		assert_eq!(apply(&room, &replay, LIMITS), Ok(false));
		assert!(!room.is_dirty());
	}

	#[tokio::test]
	async fn a_stored_waiting_update_loads_with_the_same_bounds_and_recovery() {
		let mut source = doc(1);
		let (block, first) = create_block(&mut source, "a");
		let second = append_text(&mut source, block, "b");
		let key = DocumentKey {
			project: ProjectId::new("prj_test"),
			environment: Environment::parse("test").expect("environment"),
			name: DocumentName::parse("test").expect("name"),
		};
		let store = Store::memory();
		store.append(&key, &second).await.expect("append");

		let room = Room::new(key);
		room.load(&store).await.expect("loads");
		{
			let state = room.lock();
			assert!(state.doc.pending_count() > 0);
			assert_eq!(state.retained.len(), 1);
			assert!(state.retained.len() <= MAX_RETAINED_UPDATES);
		}

		// The loaded room recovers the same way: `first` integrates and the
		// queue drains, releasing the stored charge.
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));
		assert_eq!(room.lock().doc.block_text(block).as_deref(), Some("ab"));
		assert_eq!(room.lock().doc.pending_count(), 0);
		assert!(room.lock().retained.is_empty());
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

	#[test]
	fn burst_of_500_agent_updates_does_not_lag_fanout() {
		let mut seed = doc(1);
		let (block, first) = create_block(&mut seed, "seed");
		let room = room();
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));

		let mut subscriber = room.join();
		let agent_burst = 500usize;

		for idx in 0..agent_burst {
			let delta = append_text(&mut seed, block, "x");
			assert_eq!(apply(&room, &delta, LIMITS), Ok(true));
			assert!(idx < FANOUT_CAPACITY);
		}

		for _ in 0..agent_burst {
			let received = subscriber.receiver.try_recv();
			assert!(
				matches!(received, Ok(Fanout::Message { .. })),
				"subscriber must not lag on a 500-agent burst: {received:?}"
			);
		}
	}

	#[test]
	fn cached_greetings_and_full_step2_share_buffer_until_mutation() {
		let mut seed = doc(1);
		let (block, first) = create_block(&mut seed, "hello");
		let room = room();
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));

		let step1_a = room.step1();
		let step1_b = room.step1();
		assert!(std::ptr::eq(step1_a.as_ptr(), step1_b.as_ptr()));

		let empty_vv = VersionVector::default();
		let step2_a = room.step2(&empty_vv);
		let step2_b = room.step2(&empty_vv);
		assert!(std::ptr::eq(step2_a.as_ptr(), step2_b.as_ptr()));

		let second = append_text(&mut seed, block, " world");
		assert_eq!(apply(&room, &second, LIMITS), Ok(true));

		let step1_c = room.step1();
		let step2_c = room.step2(&empty_vv);
		assert!(!std::ptr::eq(step1_a.as_ptr(), step1_c.as_ptr()));
		assert!(!std::ptr::eq(step2_a.as_ptr(), step2_c.as_ptr()));
	}

	#[test]
	fn idle_compaction_prunes_ephemeral_agent_peers() {
		let mut seed = doc(1);
		let (block, first) = create_block(&mut seed, "");
		let snap = seed.encode_snapshot();
		let room = room();
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));

		for agent_id in 10..60u64 {
			let mut agent =
				CrdtDoc::decode_snapshot(CrdtPeerId::new(agent_id).expect("peer"), &snap)
					.expect("decode");
			agent.insert_text(block, 0, "a", Track::Untracked);
			assert_eq!(apply(&room, &agent.take_delta(), LIMITS), Ok(true));
		}

		assert!(room.lock().doc.peer_count() >= 51);

		// Delete all ephemeral agent text, then run idle compaction.
		let delete_delta = {
			let mut state = room.lock();
			let len = state.doc.block_text(block).map_or(0, |s| s.len());
			state.doc.delete_text(block, 0, len, Track::Untracked);
			state.doc.take_delta()
		};
		assert!(!delete_delta.is_empty());

		room.lock().compact_in_memory(true);
		assert_eq!(room.lock().doc.peer_count(), 1);
		assert_eq!(room.lock().doc.epoch(), 1);
	}

	#[test]
	fn clean_active_room_disarms_needs_tick_until_mutated_or_emptied() {
		let mut seed = doc(1);
		let (_, first) = create_block(&mut seed, "hello");
		let room = room();
		let peer = room.join();

		// First tick observes no pending updates or changes with an active peer and disarms.
		let now = Instant::now();
		let ttl = std::time::Duration::from_mins(1);
		assert!(room.needs_tick());
		assert!(matches!(
			room.inspect_tick(now, ttl, ttl, ttl),
			TickAction::Active {
				dirty: false,
				due_changes: None
			}
		));
		assert!(!room.needs_tick());

		// Applying an update re-arms `needs_tick`.
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));
		assert!(room.needs_tick());

		// Draining pending rows and webhook changes allows the next tick to disarm again.
		let _ = room.take_rows();
		let _ = room.take_changes();
		assert!(matches!(
			room.inspect_tick(now, ttl, ttl, ttl),
			TickAction::Active {
				dirty: false,
				due_changes: None
			}
		));
		assert!(!room.needs_tick());

		// Leaving as the last peer re-arms `needs_tick` for idle eviction.
		room.leave(peer.peer);
		assert!(room.needs_tick());
	}

	#[test]
	fn compact_and_encode_populates_full_step2_cache() {
		let mut seed = doc(1);
		let (_, first) = create_block(&mut seed, "cached");
		let room = room();
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));
		assert!(room.lock().cached_full_step2.is_none());

		let (snapshot, _) = room.compact_and_encode();
		let cached = room
			.lock()
			.cached_full_step2
			.clone()
			.expect("compact populates cached_full_step2");
		let step2 = room.step2(&VersionVector::default());
		assert!(std::ptr::eq(cached.as_ptr(), step2.as_ptr()));
		assert_eq!(step2.as_ref(), protocol::step2(snapshot).as_slice());
	}
}
