---
"rust:canvist_crdt": patch
"rust:canvist_cloud": patch
---

# Harden `canvist_crdt` and `canvist_cloud` for multi-agent swarms and high fanout

- Prune unreferenced ephemeral peer IDs from `PeerTable` and `DenseVersionVector` during `CrdtDoc::compact_epoch()` (re-anchoring purged origins cleanly) and add allocation-free `canvist_crdt::protocol::encoded_presence_size()`.
- Replace `O(N)` scans in `canvist_cloud`'s `AwarenessTable` (`owned_by` / `remove_peer`) with an `O(1)` `by_owner` index and bound greeting awareness snapshots (`2,048` entries / `256 KiB`).
- Raise `Room` `FANOUT_CAPACITY` and `MAX_RETAINED_UPDATES` to `1,024`, share lazy-invalidated `Arc<[u8]>` greeting/snapshot frames zero-copy across concurrent joiners, release the room lock before presence fanout, add `Room::apply_batch` for coalesced multi-agent bursts, and run `compact_gc()` / `compact_epoch()` during compaction.
