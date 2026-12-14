---
"rust:canvist_crdt": perf
"rust:canvist_collab": perf
---

# Speed up CRDT snapshots, lazy hydration, pending queue, drags, and remote splits

Eliminates full-document reconciliation on targeted remote structural edits in `canvist_collab` (up to 485x faster on 10k-paragraph splits), fixes a local equal-`FracKey` collision desync in `DocWriter`, shrinks the binary decoder's error path in WebAssembly, and removes quadratic and per-stream allocation bottlenecks across `canvist_crdt`.

## What changed

- **Incremental structural reconciliation (`canvist_collab`):** Added an `O(log siblings)` incremental structural fast path (`crdt_doc::incremental`) for single-node remote splits, inserts, and deletions using `MovableTree::prev_sibling` instead of rebuilding full-document `DesiredCollector` hash maps (`apply_remote_structural_split/10000`: 3.78 ms -> 7.79 us, 485x faster; `/100`: 18.2 us -> 3.20 us, 5.7x faster).
- **Equal-`FracKey` collision fix (`canvist_collab`):** `DocWriter::ensure_gap_before` disambiguates colliding same-key sibling runs before local insert, split, or move operations so local documents stay strictly aligned with CRDT order, and `MovableTree::insert_node_recording` surfaces replayed move-log effects into `ChangeSet::nodes`.
- **CRDT hydration, snapshot codec, pending queue, and drag coalescing (`canvist_crdt`):**
  - `LazySnapshot::hydrate_stream` keeps `stream_ranges` immutable and tracks `unhydrated_count` instead of `O(N)` `Vec::remove(idx)` (`lazy_hydrate_1000_of_10k`: 13.27 ms -> 5.41 ms, 2.45x faster).
  - `write_stream_directory` reuses a single scratch buffer across streams with a zero-copy fast path for single-run live text streams, and `TextStream::from_decoded` moves single-leaf runs directly without reallocating (`initial_load_10k_lazy_viewport_30`: 3.87 ms -> 3.49 ms).
  - `CrdtDoc::apply_update` batches `drain_pending` once per frame with a reused scratch buffer (`out_of_order_pending_burst`: 2.30 ms -> 356 us, 6.45x faster).
  - `CrdtDoc::set_prop` and `UndoHistory` skip `old_value` cloning on untracked or coalesced writes and reuse `Value::Transform` storage in place (`scene_drag_1000_frames_in_10k_nodes`: 398 us -> 254–299 us).
  - `codec::Reader` stores `CrdtError` via a cold path and returns a zero-sized `ReadError` internally, deduplicating frame header checks and cutting `@canvist/collab` raw WASM size below baseline while avoiding stack-spilled error copies.
- **Benchmarks & budgets:** Registered `canvist_crdt` `crdt` in `tools/bench/speed.json`, added `encode_snapshot_10k`, `lazy_hydrate_1000_of_10k`, `out_of_order_pending_burst`, and `apply_remote_structural_split` benchmarks, and tightened stale `@canvist/collab` WASM budgets in `tools/bench/size.json` (`1.23 MB / 480 KB` -> `715 KB / 282 KB` document, `1.43 MB / 600 KB` -> `980 KB / 380 KB` full).
