//! Every loaded room, and the loop that persists, reports, and evicts them.
//!
//! Each [flush interval](crate::config::SyncConfig::flush_interval) the loop
//! writes rooms' queued changes to the store, fires due webhooks, and
//! unloads rooms that have had no peers for the
//! [idle eviction](crate::config::SyncConfig::idle_eviction) period, after
//! compacting them into a snapshot. Rooms are counted in and out under the
//! registry lock, so a room is never evicted while a peer is joining it.

use std::sync::Arc;
use std::sync::RwLock;
use std::sync::RwLockReadGuard;
use std::sync::RwLockWriteGuard;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Instant;

use axum::body::Bytes;
use futures_util::StreamExt;
use futures_util::stream;
use rustc_hash::FxHashMap;

use super::room::Membership;
use super::room::Room;
use super::room::TickAction;
use super::webhooks::Webhooks;
use crate::config::SyncConfig;
use crate::names::DocumentKey;
use crate::store::Store;
use crate::store::StoreError;

/// A room claimed by a batched flush, with what it is writing.
struct Claim<'a> {
	room: &'a Arc<Room>,
	_guard: tokio::sync::MutexGuard<'a, ()>,
	pending: Vec<Bytes>,
	rows: Vec<Bytes>,
}

/// Rooms persisted at once by the flush loop.
const FLUSH_CONCURRENCY: usize = 16;

/// The registry of loaded rooms.
#[derive(Debug)]
pub struct Rooms {
	loaded: RwLock<FxHashMap<DocumentKey, Arc<Room>>>,
	store: Store,
	config: SyncConfig,
	webhooks: Webhooks,
}

/// Loaded rooms and connected peers, for metrics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct RoomStats {
	/// Documents in memory.
	pub rooms: usize,
	/// Connected peers across them.
	pub peers: usize,
}

impl Rooms {
	/// An empty registry.
	pub fn new(store: Store, config: SyncConfig, webhooks: Webhooks) -> Self {
		Self {
			loaded: RwLock::default(),
			store,
			config,
			webhooks,
		}
	}

	/// The sync settings.
	pub fn config(&self) -> &SyncConfig {
		&self.config
	}

	/// The store rooms persist to.
	pub fn store(&self) -> &Store {
		&self.store
	}

	fn read(&self) -> RwLockReadGuard<'_, FxHashMap<DocumentKey, Arc<Room>>> {
		self.loaded
			.read()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
	}

	fn write(&self) -> RwLockWriteGuard<'_, FxHashMap<DocumentKey, Arc<Room>>> {
		self.loaded
			.write()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
	}

	/// Join the room for `key`, loading it from the store if needed.
	pub async fn join(&self, key: &DocumentKey) -> Result<(Arc<Room>, Membership), StoreError> {
		let existing = {
			let rooms = self.read();
			rooms.get(key).map(|room| (Arc::clone(room), room.join()))
		};
		let (room, membership) = existing.unwrap_or_else(|| {
			let mut rooms = self.write();
			let room = rooms
				.entry(key.clone())
				.or_insert_with(|| Arc::new(Room::new(key.clone())))
				.clone();
			let membership = room.join();

			(room, membership)
		});

		if let Err(error) = room.load(&self.store).await {
			room.leave(membership.peer);
			return Err(error);
		}

		Ok((room, membership))
	}

	/// The room for `key`, if it is loaded.
	pub fn get(&self, key: &DocumentKey) -> Option<Arc<Room>> {
		self.read().get(key).cloned()
	}

	/// Close and unload `key`'s room without persisting it, waiting for
	/// any persistence in progress, then delete the document from the
	/// store while holding the room's persist lock.
	pub async fn delete(&self, key: &DocumentKey) -> Result<bool, StoreError> {
		loop {
			let Some(room) = self.get(key) else {
				return self.store.delete(key).await;
			};

			let _persisting = room.lock_persisting().await;
			let removed = self.remove_if_same(key, &room);
			room.close();

			if !removed {
				continue;
			}

			return self.store.delete(key).await;
		}
	}

	fn remove_if_same(&self, key: &DocumentKey, room: &Arc<Room>) -> bool {
		let mut rooms = self.write();
		let same = rooms
			.get(key)
			.is_some_and(|loaded| Arc::ptr_eq(loaded, room));

		if same {
			rooms.remove(key);
		}

		same
	}

	/// Loaded rooms and their peers.
	pub fn stats(&self) -> RoomStats {
		let rooms = self.read();
		RoomStats {
			rooms: rooms.len(),
			peers: rooms.values().map(|room| room.peers()).sum(),
		}
	}

	fn snapshot(&self) -> Vec<Arc<Room>> {
		self.read().values().cloned().collect()
	}

	/// Snapshot only rooms that may need eviction, flushing, or webhook delivery,
	/// skipping clean active rooms without cloning their `Arc` or locking state.
	fn tick_candidates(&self) -> Vec<Arc<Room>> {
		self.read()
			.values()
			.filter(|room| room.needs_tick())
			.cloned()
			.collect()
	}

	/// One pass of the flush loop at `now`. A room that has never held
	/// content and has no peers is unloaded right away rather than waiting
	/// out the idle eviction, so opens of unwritten names cannot pile up
	/// empty rooms.
	pub async fn tick(&self, now: Instant) {
		let mut idle = Vec::new();
		let mut dirty = Vec::new();
		let mut due_webhooks = Vec::new();

		for room in self.tick_candidates() {
			match room.inspect_tick(
				now,
				self.config.idle_eviction,
				self.config.webhook_debounce,
				self.config.webhook_max_wait,
			) {
				TickAction::Evict => idle.push(room),
				TickAction::Active {
					dirty: is_dirty,
					due_changes,
				} => {
					if let Some(changes) = due_changes {
						due_webhooks.push((Arc::clone(&room), changes));
					}

					if is_dirty {
						dirty.push(room);
					}
				}
			}
		}

		if !idle.is_empty() {
			stream::iter(idle)
				.for_each_concurrent(
					FLUSH_CONCURRENCY,
					|room| async move { self.evict(&room).await },
				)
				.await;
		}

		if !dirty.is_empty() {
			self.flush_claimed(&dirty).await;
		}

		for (room, changes) in due_webhooks {
			self.webhooks.notify(room.key(), &changes);
		}
	}

	/// Write every dirty room's queued updates in one store transaction, so
	/// the store sees a constant four writes a second however many documents
	/// are being edited, then compact the rooms that crossed the threshold.
	#[cfg(test)]
	async fn flush(&self, rooms: &[Arc<Room>]) {
		let dirty: Vec<Arc<Room>> = rooms
			.iter()
			.filter(|room| room.is_dirty())
			.cloned()
			.collect();
		self.flush_claimed(&dirty).await;
	}

	async fn flush_claimed(&self, rooms: &[Arc<Room>]) {
		let mut claims = Vec::with_capacity(rooms.len());

		for room in rooms {
			if let Some(claim) = Self::claim_for_flush(room).await {
				claims.push(claim);
			}
		}

		if claims.is_empty() {
			return;
		}

		let batch: Vec<(&DocumentKey, &[u8])> = claims
			.iter()
			.flat_map(|claim| {
				claim
					.rows
					.iter()
					.map(|row| (claim.room.key(), row.as_ref()))
			})
			.collect();

		let appended = match self.store.append_batch(&batch).await {
			Ok(appended) => appended,
			Err(error) => {
				tracing::warn!(rooms = claims.len(), %error, "persisting failed; retrying next tick");

				for claim in claims {
					claim.room.requeue(claim.pending);
				}

				return;
			}
		};

		for claim in &claims {
			if let Some(rows) = appended.get(claim.room.key()) {
				claim.room.record_rows(*rows);
			}
		}

		stream::iter(claims)
			.for_each_concurrent(FLUSH_CONCURRENCY, |claim| self.compact_if_due(claim))
			.await;
	}

	async fn claim_for_flush(room: &Arc<Room>) -> Option<Claim<'_>> {
		let guard = room.try_claim()?;

		if room.is_closed() {
			return None;
		}

		let (pending, rows) = room.take_rows_async().await;

		if rows.is_empty() {
			return None;
		}

		Some(Claim {
			room,
			_guard: guard,
			pending,
			rows,
		})
	}

	async fn compact_if_due(&self, claim: Claim<'_>) {
		if claim.room.stored_rows() < self.config.compact_after {
			return;
		}

		if let Err(error) = claim.room.compact(&self.store).await {
			tracing::warn!(document = %claim.room.key(), %error, "compaction failed; retrying later");
		}
	}

	/// Compact `room`, report its last changes, and unload it unless a peer
	/// joined meanwhile.
	async fn evict(&self, room: &Arc<Room>) {
		if let Err(error) = room
			.persist(&self.store, self.config.compact_after, true)
			.await
		{
			tracing::warn!(document = %room.key(), %error, "persisting before eviction failed; keeping the room");
			return;
		}

		if let Some(changes) = room.take_changes() {
			self.webhooks.notify(room.key(), &changes);
		}

		let mut rooms = self.write();
		let unchanged = room.peers() == 0 && !room.is_dirty();

		if unchanged
			&& rooms
				.get(room.key())
				.is_some_and(|loaded| Arc::ptr_eq(loaded, room))
		{
			rooms.remove(room.key());
			tracing::debug!(document = %room.key(), "evicted idle document");
		}
	}

	/// Persist and compact every room, and report every pending change, for
	/// a graceful shutdown. Returns how many rooms failed to persist.
	pub async fn flush_all(&self) -> usize {
		let rooms = self.snapshot();
		let failures = AtomicUsize::new(0);

		stream::iter(rooms)
			.for_each_concurrent(FLUSH_CONCURRENCY, |room| self.finish(room, &failures))
			.await;

		failures.into_inner()
	}

	/// Persist and report one room at shutdown, counting a failure.
	async fn finish(&self, room: Arc<Room>, failures: &AtomicUsize) {
		let persisted = room
			.persist(&self.store, self.config.compact_after, true)
			.await;

		if let Err(error) = persisted {
			tracing::error!(document = %room.key(), %error, "could not persist at shutdown");
			failures.fetch_add(1, Ordering::Relaxed);
		}

		if let Some(changes) = room.take_changes() {
			self.webhooks.notify(room.key(), &changes);
		}
	}
}

#[cfg(test)]
mod tests {
	use std::time::Duration;

	use canvist_crdt::CrdtDoc;
	use canvist_crdt::DecodeLimits;
	use canvist_crdt::NodeId;
	use canvist_crdt::PeerId;
	use canvist_crdt::Track;

	use super::*;
	use crate::names::DocumentName;
	use crate::names::Environment;
	use crate::names::ProjectId;
	use crate::sync::room::Limits;

	const ONE_MIB: usize = 1024 * 1024;
	const SIXTEEN_MIB: usize = 16 * ONE_MIB;
	const LIMITS: Limits = Limits {
		max_update_bytes: ONE_MIB,
		max_document_bytes: SIXTEEN_MIB,
	};
	const COMPACT_IMMEDIATELY: usize = 1;
	const FIRST_CLIENT: u64 = 1;
	const SECOND_CLIENT: u64 = 2;
	const EXTRA_IDLE_SECS: u64 = 1;
	const SETTLE_YIELDS: usize = 8;

	fn doc_key(name: &str) -> DocumentKey {
		DocumentKey {
			project: ProjectId::new("prj_test"),
			environment: Environment::parse("test").expect("environment"),
			name: DocumentName::parse(name).expect("name"),
		}
	}

	fn setup() -> (Store, Arc<Rooms>, crate::sync::WebhookWorker) {
		let store = Store::memory();
		let (webhooks, worker) = Webhooks::start(store.clone(), false);
		let rooms = Arc::new(Rooms::new(store.clone(), SyncConfig::default(), webhooks));

		(store, rooms, worker)
	}

	const KIND_DOC_BLOCK: u16 = 100;

	fn append_block(source: &mut CrdtDoc) -> Vec<u8> {
		let before = source.version_vector();
		let index = source.tree().child_count(NodeId::ROOT);
		source.insert_node(
			NodeId::ROOT,
			index,
			KIND_DOC_BLOCK,
			Some(""),
			Track::Untracked,
		);

		source.encode_diff(&before)
	}

	fn stored_blocks(stored: &crate::store::StoredDocument) -> usize {
		let parts: Vec<&[u8]> = stored
			.snapshot
			.iter()
			.chain(&stored.updates)
			.map(Vec::as_slice)
			.collect();
		let merged =
			canvist_crdt::merge_updates(&parts, DecodeLimits::relay_default()).expect("merges");
		let mut doc = CrdtDoc::new(PeerId::new(999).expect("peer"));
		doc.apply_update(&merged).expect("applies");

		doc.tree().child_count(NodeId::ROOT)
	}

	async fn seed_stored_document(
		rooms: &Rooms,
		key: &DocumentKey,
		source: &mut CrdtDoc,
	) -> Arc<Room> {
		let editor: Arc<str> = Arc::from("writer");
		let (room, membership) = rooms.join(key).await.expect("joins");
		assert!(
			room.apply(
				Some(membership.peer),
				&editor,
				&append_block(source),
				LIMITS
			)
			.expect("applies")
		);
		room.leave(membership.peer);
		rooms.tick(Instant::now()).await;

		room
	}

	async fn yield_until_settled() {
		for _ in 0..SETTLE_YIELDS {
			tokio::task::yield_now().await;
		}
	}

	#[tokio::test]
	async fn delete_excludes_inflight_flush_and_refuses_later_writes() {
		let (store, rooms, _worker) = setup();
		let key = doc_key("flush-race");
		let mut source = CrdtDoc::new(PeerId::new(FIRST_CLIENT).expect("peer"));
		let editor: Arc<str> = Arc::from("writer");
		let room = seed_stored_document(&rooms, &key, &mut source).await;

		assert!(!store.load(&key).await.expect("loads").is_empty());
		assert!(
			room.apply(None, &editor, &append_block(&mut source), LIMITS)
				.expect("applies")
		);

		let claim = room.try_claim().expect("flush claims room");
		let (_pending, rows) = room.take_rows();
		let delete_task = tokio::spawn({
			let rooms = Arc::clone(&rooms);
			let key = key.clone();
			async move { rooms.delete(&key).await }
		});

		yield_until_settled().await;
		assert!(
			!delete_task.is_finished(),
			"delete waits for the in-flight flush claim"
		);

		let batch: Vec<(&DocumentKey, &[u8])> =
			rows.iter().map(|row| (&key, row.as_ref())).collect();
		store.append_batch(&batch).await.expect("appends");
		room.compact(&store).await.expect("compacts");
		drop(claim);

		assert!(delete_task.await.expect("joins").expect("deletes"));
		assert!(store.load(&key).await.expect("loads").is_empty());

		// Even if a stale peer applies after close, no later flush, persist,
		// or compaction may recreate the deleted document.
		let _ = room.apply(None, &editor, &append_block(&mut source), LIMITS);
		rooms.flush(&[Arc::clone(&room)]).await;
		room.compact(&store).await.expect("compact is a no-op");
		room.persist(&store, COMPACT_IMMEDIATELY, true)
			.await
			.expect("persist is a no-op");

		let after = store.load(&key).await.expect("loads");
		assert!(after.snapshot.is_none());
		assert!(after.updates.is_empty());
	}

	#[tokio::test]
	async fn delete_excludes_inflight_eviction_and_refuses_later_eviction() {
		let (store, rooms, _worker) = setup();
		let key = doc_key("evict-race");
		let mut source = CrdtDoc::new(PeerId::new(FIRST_CLIENT).expect("peer"));
		let editor: Arc<str> = Arc::from("writer");
		let room = seed_stored_document(&rooms, &key, &mut source).await;

		assert!(
			room.apply(None, &editor, &append_block(&mut source), LIMITS)
				.expect("applies")
		);

		let persisting = room.lock_persisting().await;
		let (_pending, rows) = room.take_rows();
		let delete_task = tokio::spawn({
			let rooms = Arc::clone(&rooms);
			let key = key.clone();
			async move { rooms.delete(&key).await }
		});

		yield_until_settled().await;
		assert!(
			!delete_task.is_finished(),
			"delete waits for the in-flight eviction persist"
		);

		let batch: Vec<(&DocumentKey, &[u8])> =
			rows.iter().map(|row| (&key, row.as_ref())).collect();
		let appended = store.append_batch(&batch).await.expect("appends");

		if let Some(appended_rows) = appended.get(&key) {
			room.record_rows(*appended_rows);
		}

		room.compact(&store).await.expect("compacts");
		drop(persisting);

		assert!(delete_task.await.expect("joins").expect("deletes"));
		assert!(store.load(&key).await.expect("loads").is_empty());

		// An eviction snapshotted before the delete that runs afterwards must
		// neither write to the store nor evict a reopened room.
		let _ = room.apply(None, &editor, &append_block(&mut source), LIMITS);
		rooms.evict(&room).await;

		let after = store.load(&key).await.expect("loads");
		assert!(after.snapshot.is_none());
		assert!(after.updates.is_empty());
	}

	#[tokio::test]
	async fn snapshotted_eviction_after_delete_leaves_store_empty() {
		let (store, rooms, _worker) = setup();
		let key = doc_key("evict-after-delete");
		let mut source = CrdtDoc::new(PeerId::new(FIRST_CLIENT).expect("peer"));
		let editor: Arc<str> = Arc::from("writer");
		let stale = seed_stored_document(&rooms, &key, &mut source).await;

		assert!(
			stale
				.apply(None, &editor, &append_block(&mut source), LIMITS)
				.expect("applies")
		);
		assert!(rooms.delete(&key).await.expect("deletes"));

		rooms.evict(&stale).await;

		let after = store.load(&key).await.expect("loads");
		assert!(after.snapshot.is_none());
		assert!(after.updates.is_empty());
	}

	#[tokio::test]
	async fn reopening_a_deleted_document_starts_empty_and_persists() {
		let (store, rooms, _worker) = setup();
		let key = doc_key("reopen");
		let mut first = CrdtDoc::new(PeerId::new(FIRST_CLIENT).expect("peer"));
		let original = seed_stored_document(&rooms, &key, &mut first).await;

		assert!(rooms.delete(&key).await.expect("deletes"));
		assert!(store.load(&key).await.expect("loads").is_empty());

		let (reopened, membership) = rooms.join(&key).await.expect("rejoins");
		assert!(!Arc::ptr_eq(&original, &reopened));
		assert!(!reopened.is_closed());
		let mut check_doc = CrdtDoc::new(PeerId::new(999).expect("peer"));
		check_doc
			.apply_update(&reopened.encode_state())
			.expect("decodes");
		assert_eq!(check_doc.tree().child_count(NodeId::ROOT), 0);

		let mut second = CrdtDoc::new(PeerId::new(SECOND_CLIENT).expect("peer"));
		let editor: Arc<str> = Arc::from("writer");
		assert!(
			reopened
				.apply(
					Some(membership.peer),
					&editor,
					&append_block(&mut second),
					LIMITS
				)
				.expect("applies")
		);
		reopened.leave(membership.peer);

		rooms.tick(Instant::now()).await;
		let flushed = store.load(&key).await.expect("loads");
		assert_eq!(flushed.updates.len(), 1);
		assert_eq!(stored_blocks(&flushed), 1);

		let after_idle =
			Instant::now() + rooms.config().idle_eviction + Duration::from_secs(EXTRA_IDLE_SECS);
		rooms.tick(after_idle).await;

		let compacted = store.load(&key).await.expect("loads");
		assert!(compacted.snapshot.is_some());
		assert!(compacted.updates.is_empty());
		assert_eq!(stored_blocks(&compacted), 1);
		assert!(rooms.get(&key).is_none());
	}
}
