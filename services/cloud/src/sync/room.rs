//! One loaded document and the peers connected to it.
//!
//! A room holds the document's yrs state in memory, applies updates from
//! its peers, and fans the changes out to the others. Updates are applied
//! through [`Reorder`], so one that overtakes an earlier update from the
//! same client waits for it instead of tripping the yrs 0.28 divergence bug.
//! What actually changed (the transaction's delta) is what gets broadcast
//! and persisted, so duplicates cost nothing.
//!
//! Persistence is write-behind: changes queue in memory and
//! [`Room::persist`] appends them to the store as one merged update on the
//! next flush tick. A crash loses at most one tick of changes on the server;
//! clients still hold them and send them again when they reconnect, because
//! y-sync starts every connection by exchanging what each side is missing.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::btree_map::Entry;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Instant;

use canvist_collab::Reorder;
use sha2::Digest;
use sha2::Sha256;
use tokio::sync::OnceCell;
use tokio::sync::broadcast;
use yrs::Doc;
use yrs::ReadTxn;
use yrs::StateVector;
use yrs::Transact;
use yrs::Update;
use yrs::block::ClientID;
use yrs::sync::AwarenessUpdate;
use yrs::updates::decoder::Decode;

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
/// Bound readiness scans even when each retained update is tiny. An update
/// that arrives at the bound makes the room forget the ones still held, which
/// [`Room::apply`] explains.
const MAX_RETAINED_UPDATES: usize = 128;

/// What a room sends its peers.
#[derive(Clone, Debug)]
pub enum Fanout {
	/// A y-protocols message for every peer except `from`, or for all of
	/// them when `from` is `None`.
	Message {
		/// The peer the change came from.
		from: Option<PeerId>,
		/// The encoded message.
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
	doc: Doc,
	reorder: Reorder,
	/// Every update the document does not hold whole yet, by fingerprint, and
	/// what it still occupies: held by Reorder or kept pending by yrs. A charge
	/// goes as soon as the update integrates, and a fingerprint found here is a
	/// replay.
	retained: BTreeMap<[u8; 32], Retained>,
	/// Cached sum of `retained` byte charges for O(1) admission checks.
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

/// What an update the document does not hold whole yet still occupies.
struct Retained {
	/// The end of the furthest clock range the update adds or deletes, per
	/// client. The document holds the whole update once its state vector
	/// reaches them.
	needs: Vec<(ClientID, u32)>,
	/// The update's size, in encoded bytes.
	bytes: usize,
}

impl Retained {
	fn new(update: &Update, bytes: usize) -> Self {
		fn max_ends(ranges: &yrs::IdSet) -> impl Iterator<Item = (ClientID, u32)> + '_ {
			ranges.iter().filter_map(|(client, ranges)| {
				ranges
					.iter()
					.map(|range| range.end)
					.max()
					.map(|end| (*client, end))
			})
		}

		let insertions = update.insertions(true);
		Self {
			needs: max_ends(&insertions)
				.chain(max_ends(update.delete_set()))
				.collect(),
			bytes,
		}
	}

	/// Whether the document at `state` holds the whole update, so that nothing
	/// of it is waiting outside the document.
	fn is_applied(&self, state: &StateVector) -> bool {
		self.needs
			.iter()
			.all(|(client, end)| state.get(client) >= *end)
	}
}

/// A peer's membership of a room.
#[derive(Debug)]
pub struct Membership {
	/// The peer's id in the room.
	pub peer: PeerId,
	/// The room's messages for this peer.
	pub receiver: broadcast::Receiver<Fanout>,
}

impl Room {
	/// An empty room for `key`; call [`Room::load`] before use.
	pub fn new(key: DocumentKey) -> Self {
		let (fanout, _) = broadcast::channel(FANOUT_CAPACITY);
		Self {
			key,
			state: Mutex::new(RoomState {
				doc: Doc::new(),
				reorder: Reorder::default(),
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

		// Build the yrs document without holding `self.state` and offload
		// larger snapshots to the blocking pool so Tokio workers stay responsive.
		let build_doc = move || rebuild_stored_doc(&stored, &key);

		let (doc, reorder, retained, retained_bytes) = if total_bytes >= BLOCKING_LOAD_THRESHOLD {
			tokio::task::spawn_blocking(build_doc)
				.await
				.unwrap_or_else(|_| (Doc::new(), Reorder::default(), BTreeMap::new(), 0))
		} else {
			build_doc()
		};

		let mut state = self.lock();
		state.doc = doc;
		state.reorder = reorder;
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

	/// Sync step 1 carrying the room's state vector.
	pub fn step1(&self) -> Vec<u8> {
		protocol::step1(&self.lock().doc.transact().state_vector())
	}

	/// Sync step 2: what a peer with `state` is missing.
	pub fn step2(&self, state: &StateVector) -> Vec<u8> {
		let update = self.lock().doc.transact().encode_diff_v1(state);
		protocol::step2(update)
	}

	/// Every peer's presence, if anyone published some.
	pub fn awareness(&self) -> Option<Vec<u8>> {
		self.lock().awareness.snapshot().map(protocol::awareness)
	}

	/// The whole document as one v1 update.
	pub fn encode_state(&self) -> Vec<u8> {
		self.lock()
			.doc
			.transact()
			.encode_state_as_update_v1(&StateVector::default())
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
		let decoded = validate::decode_and_check(update, limits.max_update_bytes)?;
		let mut state = self.lock();

		// Only hash for replay deduplication when updates are currently retained;
		// on the common in-order path `retained` is empty and no SHA-256 is needed.
		let mut fingerprint = None;

		if !state.retained.is_empty() {
			let digest: [u8; 32] = Sha256::digest(update).into();

			if state.retained.contains_key(&digest) {
				return Ok(false);
			}

			fingerprint = Some(digest);
		}

		state.admit(update.len(), limits)?;

		let delta = state.integrate_decoded(decoded, update, fingerprint);

		if delta.is_empty() || delta.as_slice() == Update::EMPTY_V1 {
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
	/// other peers. Unlike the reference y-websocket server, the sender does
	/// not get its own state back: clients ignore it, and with carets moving
	/// on every keystroke it was a third of a typing peer's traffic.
	/// Transports send a keepalive to quiet sockets instead.
	pub fn apply_awareness(&self, peer: PeerId, update: AwarenessUpdate) {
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

	/// Disconnect every peer, as when the document is deleted.
	pub fn close(&self) {
		let _ = self.fanout.send(Fanout::Closed);
	}

	/// Whether the room has had no peers for at least `ttl`.
	pub fn is_idle(&self, now: Instant, ttl: std::time::Duration) -> bool {
		self.lock()
			.idle_since
			.is_some_and(|since| now.duration_since(since) >= ttl)
	}

	/// Whether changes are waiting to be persisted.
	pub fn is_dirty(&self) -> bool {
		!self.lock().pending.is_empty()
	}

	/// The changes due for a webhook: quiet for `debounce`, or pending for
	/// `max_wait` while edits keep coming.
	pub fn take_due_changes(
		&self,
		now: Instant,
		debounce: std::time::Duration,
		max_wait: std::time::Duration,
	) -> Option<Changes> {
		let mut state = self.lock();
		let due = state.changes.as_ref().is_some_and(|changes| {
			now.duration_since(changes.last) >= debounce
				|| now.duration_since(changes.first) >= max_wait
		});
		due.then(|| state.changes.take()).flatten()
	}

	/// Changes not yet reported by a webhook, regardless of debounce.
	pub fn take_changes(&self) -> Option<Changes> {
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

	/// Claim the room for a batched flush, unless another persist (an
	/// eviction or shutdown) holds it. The guard keeps compaction exclusive.
	pub(super) fn try_claim(&self) -> Option<tokio::sync::MutexGuard<'_, ()>> {
		self.persisting.try_lock().ok()
	}

	/// Take the queued updates, and the rows to store for them: chunks of at
	/// most [`MERGE_CHUNK`] merged into one, or the updates one by one if a
	/// chunk does not merge. Merging is quadratic in yrs, so a backlog (after
	/// a store outage, say) is merged in chunks rather than all at once.
	pub(super) fn take_rows(&self) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
		let pending = std::mem::take(&mut self.lock().pending);
		let rows = pending
			.chunks(MERGE_CHUNK)
			.flat_map(|chunk| {
				if chunk.len() == 1 {
					return chunk.to_vec();
				}
				yrs::merge_updates_v1(chunk).map_or_else(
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
		let (snapshot, through) = {
			let state = self.lock();
			let snapshot = state
				.doc
				.transact()
				.encode_state_as_update_v1(&StateVector::default());
			(snapshot, state.last_seq)
		};
		store.compact(&self.key, &snapshot, through).await?;
		let mut state = self.lock();
		state.stored_rows = 0;
		state.size = snapshot.len() + state.pending.iter().map(Vec::len).sum::<usize>();
		Ok(())
	}
}

impl RoomState {
	/// Check the room's size and retention bounds for an incoming update,
	/// forgetting unintegrated reorder entries when nothing is pending in yrs.
	fn admit(&mut self, update_len: usize, limits: Limits) -> Result<(), Rejected> {
		let admitted_bytes = self
			.size
			.checked_add(self.retained_bytes)
			.and_then(|bytes| bytes.checked_add(update_len));

		if self.retained.len() < MAX_RETAINED_UPDATES
			&& admitted_bytes.is_some_and(|bytes| bytes <= limits.max_document_bytes)
		{
			return Ok(());
		}

		// A document that fills the limit by itself has no room, and while
		// yrs keeps an update or delete set pending, its charge bounds real
		// memory that only the missing updates release.
		let document_full = self
			.size
			.checked_add(update_len)
			.is_none_or(|bytes| bytes > limits.max_document_bytes);

		if document_full || self.holds_pending() {
			return Err(Rejected::DocumentFull);
		}

		// All that is left is what Reorder holds: never integrated,
		// broadcast or persisted, so its clients send it again at the next
		// resync, which starts from the document's state vector.
		self.retained.clear();
		self.retained_bytes = 0;
		self.reorder = Reorder::default();
		Ok(())
	}

	/// Apply an already-decoded `update` through the reorder buffer (or
	/// directly on the in-order fast path) and return the delta that
	/// actually integrated.
	fn integrate_decoded(
		&mut self,
		decoded: validate::DecodedUpdate,
		bytes: &[u8],
		fingerprint: Option<[u8; 32]>,
	) -> Vec<u8> {
		let validate::DecodedUpdate {
			update,
			simple_single_client,
		} = decoded;

		if update.is_empty() {
			return Vec::new();
		}

		let (outcome, delta) = {
			let mut txn = self.doc.transact_mut();
			integrate_in_txn(
				&mut txn,
				&mut self.reorder,
				simple_single_client,
				update,
				bytes,
			)
		};

		sync_retained(
			&mut self.retained,
			&mut self.retained_bytes,
			outcome,
			bytes,
			fingerprint,
		);

		delta
	}

	/// Whether yrs itself keeps an update or a delete set waiting for missing
	/// items. Only those items release it.
	fn holds_pending(&self) -> bool {
		has_pending_store(&self.doc.transact())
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

/// What remains outside the document after applying one update.
enum Integrated {
	/// Neither Reorder nor yrs holds anything waiting.
	Clear,
	/// At least one update is still held by Reorder or kept pending by yrs.
	Pending {
		state: StateVector,
		/// The incoming update's charge if it was not dropped on error and may
		/// still be waiting outside the document.
		incoming: Option<Retained>,
	},
}

fn sync_retained(
	retained: &mut BTreeMap<[u8; 32], Retained>,
	retained_bytes: &mut usize,
	outcome: Integrated,
	bytes: &[u8],
	fingerprint: Option<[u8; 32]>,
) {
	let Integrated::Pending { state, incoming } = outcome else {
		if !retained.is_empty() {
			retained.clear();
			*retained_bytes = 0;
		}

		return;
	};

	// An update the document now holds whole has been broadcast and queued for
	// the store, so it occupies nothing here: drop its charge. What is left is
	// either still held or still pending, and stays charged.
	retained.retain(|_, entry| {
		if entry.is_applied(&state) {
			*retained_bytes -= entry.bytes;
			false
		} else {
			true
		}
	});

	if let Some(entry) = incoming
		&& !entry.is_applied(&state)
	{
		let digest = fingerprint.unwrap_or_else(|| Sha256::digest(bytes).into());

		if let Entry::Vacant(slot) = retained.entry(digest) {
			*retained_bytes += entry.bytes;
			slot.insert(entry);
		}
	}

	debug_assert_eq!(
		*retained_bytes,
		retained.values().map(|entry| entry.bytes).sum::<usize>()
	);
}

const BLOCKING_LOAD_THRESHOLD: usize = 16 * 1024;

fn stored_byte_len(stored: &crate::store::StoredDocument) -> usize {
	stored.snapshot.as_ref().map_or(0, Vec::len)
		+ stored.updates.iter().map(Vec::len).sum::<usize>()
}

fn rebuild_stored_doc(
	stored: &crate::store::StoredDocument,
	key: &DocumentKey,
) -> (Doc, Reorder, BTreeMap<[u8; 32], Retained>, usize) {
	let doc = Doc::new();
	let mut reorder = Reorder::default();
	let mut retained = BTreeMap::new();
	let mut retained_bytes = 0usize;

	{
		let mut txn = doc.transact_mut();

		for bytes in stored.snapshot.iter().chain(&stored.updates) {
			let Ok(update) = Update::decode_v1(bytes) else {
				tracing::error!(
					document = %key,
					"skipping a stored update that does not decode"
				);
				continue;
			};

			if update.is_empty() {
				continue;
			}

			let outcome = integrate_stored_update(&mut txn, &mut reorder, update, bytes);
			sync_retained(&mut retained, &mut retained_bytes, outcome, bytes, None);
		}
	}

	(doc, reorder, retained, retained_bytes)
}

fn integrate_stored_update(
	txn: &mut yrs::TransactionMut<'_>,
	reorder: &mut Reorder,
	update: Update,
	bytes: &[u8],
) -> Integrated {
	let ready = Reorder::is_ready(&update, &txn.state_vector());

	if ready && !reorder.is_waiting() && !has_pending_store(txn) {
		let applied_ok = apply_update_logged(txn, update);

		if !has_pending_store(txn) {
			return Integrated::Clear;
		}

		let incoming = applied_ok
			.then(|| Update::decode_v1(bytes).ok())
			.flatten()
			.map(|decoded| Retained::new(&decoded, bytes.len()));

		return Integrated::Pending {
			state: txn.state_vector(),
			incoming,
		};
	}

	let entry = Retained::new(&update, bytes.len());
	let incoming = apply_or_hold(txn, reorder, ready, update, entry);

	if !reorder.is_waiting() && !has_pending_store(txn) {
		return Integrated::Clear;
	}

	Integrated::Pending {
		state: txn.state_vector(),
		incoming,
	}
}

fn integrate_in_txn(
	txn: &mut yrs::TransactionMut<'_>,
	reorder: &mut Reorder,
	simple_single_client: bool,
	update: Update,
	bytes: &[u8],
) -> (Integrated, Vec<u8>) {
	let update = if simple_single_client {
		match try_fast_integrate(txn, reorder, update, bytes) {
			Ok(outcome) => return outcome,
			Err(remaining) => remaining,
		}
	} else {
		update
	};

	let entry = Retained::new(&update, bytes.len());
	let ready = Reorder::is_ready(&update, txn.before_state());
	let incoming = apply_or_hold(txn, reorder, ready, update, entry);
	let delta = txn.encode_update_v1();

	if !reorder.is_waiting() && !has_pending_store(txn) {
		return (Integrated::Clear, delta);
	}

	(
		Integrated::Pending {
			state: txn.state_vector(),
			incoming,
		},
		delta,
	)
}

/// Fast path for a single-client, non-skip, delete-free update whose items
/// start right at the document's current clock with nothing pending.
/// Integrating it leaves `bytes` itself as the exact v1 delta, avoiding
/// `txn.state_vector()` and `txn.encode_update_v1()`.
fn try_fast_integrate(
	txn: &mut yrs::TransactionMut<'_>,
	reorder: &Reorder,
	update: Update,
	bytes: &[u8],
) -> Result<(Integrated, Vec<u8>), Update> {
	if reorder.is_waiting() || has_pending_store(txn) || !update.delete_set().is_empty() {
		return Err(update);
	}

	let can_fast = {
		let lower = update.state_vector_lower();
		let mut iter = lower.iter();
		matches!(
			(iter.next(), iter.next()),
			(Some((&client, &clock)), None) if clock == txn.before_state().get(&client)
		)
	};

	if !can_fast {
		return Err(update);
	}

	let applied_ok = apply_update_logged(txn, update);
	let pending = has_pending_store(txn);

	if applied_ok && !pending {
		return Ok((Integrated::Clear, bytes.to_vec()));
	}

	let delta = txn.encode_update_v1();

	if !pending {
		return Ok((Integrated::Clear, delta));
	}

	// Cold path: a single-client update starting at its client's current clock
	// was kept pending by yrs because it references a missing item from another
	// client. Re-decode here so the common in-order fast path pays nothing.
	let incoming = applied_ok
		.then(|| Update::decode_v1(bytes).ok())
		.flatten()
		.map(|decoded| Retained::new(&decoded, bytes.len()));

	Ok((
		Integrated::Pending {
			state: txn.state_vector(),
			incoming,
		},
		delta,
	))
}

/// Apply `update` directly when ready, or hold it in `reorder`. When `update`
/// applies directly and `reorder` has waiting updates, drains any that become
/// ready. Returns `Some(entry)` when `update` may still be held by `reorder`
/// or kept pending by `yrs`.
fn apply_or_hold(
	txn: &mut yrs::TransactionMut<'_>,
	reorder: &mut Reorder,
	ready: bool,
	update: Update,
	entry: Retained,
) -> Option<Retained> {
	if ready {
		let applied_ok = apply_update_logged(txn, update);

		if reorder.is_waiting() {
			// Re-read the state after each update, so one that yrs keeps
			// pending never releases its client's later updates.
			while let Some(next) = reorder.take_next(&txn.state_vector()) {
				apply_update_logged(txn, next);
			}
		}

		// `update` never entered `reorder`. If it failed to apply it was
		// dropped; if yrs holds nothing pending, it integrated whole.
		return (applied_ok && has_pending_store(txn)).then_some(entry);
	}

	reorder.hold(update);
	Some(entry)
}

fn has_pending_store(txn: &impl ReadTxn) -> bool {
	txn.store().pending_update().is_some() || txn.store().pending_ds().is_some()
}

fn apply_update_logged(txn: &mut yrs::TransactionMut<'_>, update: Update) -> bool {
	match txn.apply_update(update) {
		Ok(()) => true,
		Err(error) => {
			tracing::warn!(%error, "update did not integrate");
			false
		}
	}
}

#[cfg(test)]
mod tests {
	use canvist_collab::keys;
	use yrs::Array;
	use yrs::MapPrelim;

	use super::*;
	use crate::names::DocumentName;
	use crate::names::Environment;
	use crate::names::ProjectId;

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

	/// A valid block insertion; later calls depend on earlier ones.
	fn append(doc: &Doc) -> Vec<u8> {
		let blocks = doc.get_or_insert_array(keys::ROOT);
		let mut txn = doc.transact_mut();
		blocks.push_back(&mut txn, MapPrelim::default());
		txn.encode_update_v1()
	}

	fn apply(room: &Room, update: &[u8], limits: Limits) -> Result<bool, Rejected> {
		room.apply(None, &Arc::from("writer"), update, limits)
	}

	fn blocks(room: &Room) -> u32 {
		let state = room.lock();
		let blocks = state.doc.get_or_insert_array(keys::ROOT);
		let txn = state.doc.transact();
		blocks.len(&txn)
	}

	fn retained_bytes(room: &Room) -> usize {
		let state = room.lock();
		let sum: usize = state.retained.values().map(|charge| charge.bytes).sum();
		assert_eq!(state.retained_bytes, sum);
		state.retained_bytes
	}

	/// A block `client` appends after applying `update`, so it builds on
	/// whatever that ends with.
	fn appended_after(update: &[u8], client: u64) -> Vec<u8> {
		let peer = Doc::with_client_id(client);
		peer.transact_mut()
			.apply_update(Update::decode_v1(update).expect("decodes"))
			.expect("applies");
		append(&peer)
	}

	#[test]
	fn held_updates_are_forgotten_at_the_document_limit() {
		let source = Doc::with_client_id(1);
		let first = append(&source);
		let second = append(&source);
		let third = append(&source);
		let room = room();
		let limits = Limits {
			max_document_bytes: second.len() + third.len() - 1,
			..LIMITS
		};

		assert_eq!(apply(&room, &second, limits), Ok(false));
		// Two held updates would pass the limit, so the first is forgotten for
		// the second, which is held in its place.
		assert_eq!(apply(&room, &third, limits), Ok(false));
		assert_eq!(retained_bytes(&room), third.len());
		assert!(!room.is_dirty());
		assert_eq!(room.encode_state(), Update::EMPTY_V1);

		// The first block integrates, but the third still waits for the second,
		// which was forgotten and arrives again from its client.
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));
		assert_eq!(room.lock().retained.len(), 1);
		assert_eq!(retained_bytes(&room), third.len());
		assert_eq!(apply(&room, &second, LIMITS), Ok(true));
		assert!(room.lock().retained.is_empty());
		assert_eq!(retained_bytes(&room), 0);
		assert!(!room.lock().reorder.is_waiting());

		// A document that fills the limit by itself still refuses.
		let limits = Limits {
			max_document_bytes: room.lock().size,
			..LIMITS
		};
		assert_eq!(
			apply(&room, &append(&source), limits),
			Err(Rejected::DocumentFull)
		);
	}

	#[test]
	fn repeated_held_updates_leave_room_for_their_prerequisite() {
		let source = Doc::with_client_id(1);
		let first = append(&source);
		let second = append(&source);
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
			room.encode_state(),
			source
				.transact()
				.encode_state_as_update_v1(&StateVector::default())
		);
		assert!(!room.lock().reorder.is_waiting());
		assert!(room.lock().retained.is_empty());

		let third = append(&source);
		let limits = Limits {
			max_document_bytes: room.lock().size + third.len(),
			..LIMITS
		};
		assert_eq!(apply(&room, &third, limits), Ok(true));
	}

	#[test]
	fn updates_pending_inside_yrs_count_toward_the_document_limit() {
		let alice = Doc::with_client_id(1);
		let first = append(&alice);
		let bob = Doc::with_client_id(2);
		bob.transact_mut()
			.apply_update(Update::decode_v1(&first).expect("decodes"))
			.expect("applies");
		let second = append(&bob);
		let third = append(&bob);
		let room = room();
		let limits = Limits {
			max_document_bytes: second.len() + third.len() - 1,
			..LIMITS
		};

		assert_eq!(apply(&room, &second, limits), Ok(false));
		assert!(!room.lock().reorder.is_waiting());
		assert!(
			room.lock()
				.doc
				.transact()
				.store()
				.pending_update()
				.is_some()
		);
		assert_eq!(apply(&room, &third, limits), Err(Rejected::DocumentFull));

		assert_eq!(apply(&room, &first, LIMITS), Ok(true));
		assert!(room.lock().retained.is_empty());
		assert!(
			room.lock()
				.doc
				.transact()
				.store()
				.pending_update()
				.is_none()
		);
		assert_eq!(apply(&room, &third, LIMITS), Ok(true));
		assert_eq!(
			room.encode_state(),
			bob.transact()
				.encode_state_as_update_v1(&StateVector::default())
		);
	}

	#[test]
	fn held_updates_are_forgotten_at_the_count_limit() {
		let source = Doc::with_client_id(1);
		let _first = append(&source);
		let room = room();
		let editor = Arc::from("writer");
		let mut replay = Vec::new();

		for index in 0..MAX_RETAINED_UPDATES + 10 {
			let update = append(&source);
			assert_eq!(
				room.apply(Some(index as u64), &editor, &update, LIMITS),
				Ok(false)
			);
			// The update that reaches the limit makes room for itself.
			assert_eq!(room.lock().retained.len(), index % MAX_RETAINED_UPDATES + 1);
			let _ = retained_bytes(&room);

			if index == 0 {
				replay = update;
			}
		}

		// The first update was forgotten with the rest, so it is held again.
		assert_eq!(apply(&room, &replay, LIMITS), Ok(false));
		assert_eq!(room.lock().retained.len(), 11);
		let _ = retained_bytes(&room);
		assert!(!room.is_dirty());
	}

	#[test]
	fn one_orphan_update_does_not_charge_honest_edits() {
		let orphaned = Doc::with_client_id(1);
		let first = append(&orphaned);
		let orphan = append(&orphaned);
		let honest = Doc::with_client_id(2);
		let room = room();

		assert_eq!(apply(&room, &orphan, LIMITS), Ok(false));
		assert!(room.lock().reorder.is_waiting());
		assert_eq!(retained_bytes(&room), orphan.len());

		for _ in 0..200 {
			assert_eq!(apply(&room, &append(&honest), LIMITS), Ok(true));
		}

		assert_eq!(blocks(&room), 200);
		assert_eq!(room.lock().retained.len(), 1);
		assert_eq!(retained_bytes(&room), orphan.len());
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));
		assert!(!room.lock().reorder.is_waiting());
		assert!(room.lock().retained.is_empty());
		assert_eq!(retained_bytes(&room), 0);
		assert_eq!(blocks(&room), 202);

		// A subsequent in-order update from the first client still integrates.
		let next = append(&orphaned);
		assert_eq!(apply(&room, &next, LIMITS), Ok(true));
		assert!(room.lock().retained.is_empty());
		assert_eq!(retained_bytes(&room), 0);
		assert_eq!(blocks(&room), 203);
	}

	#[test]
	fn resolving_one_held_update_drops_only_its_charge() {
		let alice = Doc::with_client_id(1);
		let alice_first = append(&alice);
		let alice_orphan = append(&alice);
		let bob = Doc::with_client_id(2);
		let bob_first = append(&bob);
		let bob_orphan = append(&bob);
		let room = room();

		assert_eq!(apply(&room, &alice_orphan, LIMITS), Ok(false));
		assert_eq!(apply(&room, &bob_orphan, LIMITS), Ok(false));
		assert_eq!(room.lock().retained.len(), 2);
		assert_eq!(retained_bytes(&room), alice_orphan.len() + bob_orphan.len());

		assert_eq!(apply(&room, &alice_first, LIMITS), Ok(true));
		assert!(room.lock().reorder.is_waiting());
		assert_eq!(room.lock().retained.len(), 1);
		assert_eq!(retained_bytes(&room), bob_orphan.len());
		assert_eq!(blocks(&room), 2);

		assert_eq!(apply(&room, &bob_first, LIMITS), Ok(true));
		assert!(!room.lock().reorder.is_waiting());
		assert!(room.lock().retained.is_empty());
		assert_eq!(retained_bytes(&room), 0);
		assert_eq!(blocks(&room), 4);
	}

	#[test]
	fn honest_edits_are_not_charged_while_yrs_keeps_an_update_pending() {
		let alice = Doc::with_client_id(1);
		let first = append(&alice);
		// Bob's first block sits after alice's, which the room has not seen.
		let orphan = appended_after(&first, 2);
		let carol = Doc::with_client_id(3);
		let room = room();

		assert_eq!(apply(&room, &orphan, LIMITS), Ok(false));
		assert!(room.lock().holds_pending());
		assert_eq!(retained_bytes(&room), orphan.len());

		for _ in 0..200 {
			assert_eq!(apply(&room, &append(&carol), LIMITS), Ok(true));
		}

		assert_eq!(blocks(&room), 200);
		assert_eq!(room.lock().retained.len(), 1);
		assert_eq!(retained_bytes(&room), orphan.len());
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));
		assert!(!room.lock().holds_pending());
		assert!(room.lock().retained.is_empty());
		assert_eq!(retained_bytes(&room), 0);
		assert_eq!(blocks(&room), 202);
	}

	#[test]
	fn a_pending_update_inside_yrs_keeps_the_room_count_limit() {
		let alice = Doc::with_client_id(1);
		let first = append(&alice);
		let room = room();
		// One block from each of as many peers, all waiting for alice's.
		for client in 2..=(MAX_RETAINED_UPDATES as u64 + 1) {
			assert_eq!(
				apply(&room, &appended_after(&first, client), LIMITS),
				Ok(false)
			);
		}

		assert!(room.lock().holds_pending());
		assert_eq!(
			apply(
				&room,
				&appended_after(&first, MAX_RETAINED_UPDATES as u64 + 2),
				LIMITS
			),
			Err(Rejected::DocumentFull)
		);
		// Not even alice's first block, which would let them all integrate.
		assert_eq!(apply(&room, &first, LIMITS), Err(Rejected::DocumentFull));
		assert_eq!(room.lock().retained.len(), MAX_RETAINED_UPDATES);
		let _ = retained_bytes(&room);
		assert_eq!(blocks(&room), 0);
	}

	#[test]
	fn a_pending_delete_set_inside_yrs_keeps_the_room_count_limit() {
		let alice = Doc::with_client_id(1);
		let first = append(&alice);
		let room = room();
		// Each peer appends a block after alice's, then removes it in a later
		// update: the room cannot place the block, so it cannot apply the
		// deletion either.
		let removed_after = |client: u64| {
			let peer = Doc::with_client_id(client);
			peer.transact_mut()
				.apply_update(Update::decode_v1(&first).expect("decodes"))
				.expect("applies");
			let blocks = peer.get_or_insert_array(keys::ROOT);
			let mut txn = peer.transact_mut();
			blocks.push_back(&mut txn, MapPrelim::default());
			let inserted = txn.encode_update_v1();
			drop(txn);
			let mut txn = peer.transact_mut();
			blocks.remove_range(&mut txn, 1, 1);
			let removed = txn.encode_update_v1();
			yrs::merge_updates_v1([inserted, removed]).expect("merges")
		};

		for client in 2..=(MAX_RETAINED_UPDATES as u64 + 1) {
			assert_eq!(apply(&room, &removed_after(client), LIMITS), Ok(false));
		}

		assert!(room.lock().holds_pending());
		assert!(room.lock().doc.transact().store().pending_ds().is_some());
		assert_eq!(
			apply(
				&room,
				&removed_after(MAX_RETAINED_UPDATES as u64 + 2),
				LIMITS
			),
			Err(Rejected::DocumentFull)
		);
		assert_eq!(room.lock().retained.len(), MAX_RETAINED_UPDATES);
		let _ = retained_bytes(&room);
	}

	#[test]
	fn rebuilding_stored_doc_retains_only_unintegrated_updates() {
		let orphaned = Doc::with_client_id(1);
		let _first = append(&orphaned);
		let orphan = append(&orphaned);
		let honest = Doc::with_client_id(2);
		let mut updates = vec![orphan.clone()];
		updates.extend((0..200).map(|_| append(&honest)));

		let stored = crate::store::StoredDocument {
			snapshot: None,
			updates,
			last_seq: 201,
		};
		let key = room().key().clone();
		let (doc, reorder, retained, bytes) = rebuild_stored_doc(&stored, &key);

		assert!(reorder.is_waiting());
		assert_eq!(retained.len(), 1);
		assert_eq!(bytes, orphan.len());
		let blocks = doc.get_or_insert_array(keys::ROOT);
		assert_eq!(blocks.len(&doc.transact()), 200);
	}

	#[test]
	fn delete_only_updates_wait_with_a_charge_and_release_it() {
		let source = Doc::with_client_id(1);
		let first = append(&source);
		let blocks = source.get_or_insert_array(keys::ROOT);
		let deletion = {
			let mut txn = source.transact_mut();
			blocks.remove_range(&mut txn, 0, 1);
			txn.encode_update_v1()
		};
		let room = room();

		for _ in 0..512 {
			assert_eq!(apply(&room, &deletion, LIMITS), Ok(false));
		}

		assert_eq!(room.lock().retained.len(), 1);
		assert_eq!(retained_bytes(&room), deletion.len());
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));
		assert!(room.lock().retained.is_empty());
		assert_eq!(retained_bytes(&room), 0);
		assert!(!room.lock().reorder.is_waiting());
		assert_eq!(
			room.encode_state(),
			source
				.transact()
				.encode_state_as_update_v1(&StateVector::default())
		);
	}

	#[test]
	fn a_partially_integrated_update_keeps_its_charge() {
		let alice = Doc::with_client_id(1);
		let first = append(&alice);
		let bob = Doc::with_client_id(2);
		bob.transact_mut()
			.apply_update(Update::decode_v1(&first).expect("decodes"))
			.expect("applies");
		let orphan = append(&bob);
		let carol = Doc::with_client_id(3);
		let ready = append(&carol);
		let mixed = yrs::merge_updates_v1([orphan, ready]).expect("merges");
		let room = room();

		assert_eq!(apply(&room, &mixed, LIMITS), Ok(true));
		assert_eq!(retained_bytes(&room), mixed.len());
		assert!(
			room.lock()
				.doc
				.transact()
				.store()
				.pending_update()
				.is_some()
		);
		assert_eq!(apply(&room, &mixed, LIMITS), Ok(false));
		assert_eq!(apply(&room, &first, LIMITS), Ok(true));
		assert!(room.lock().retained.is_empty());
		assert_eq!(retained_bytes(&room), 0);
	}
}
