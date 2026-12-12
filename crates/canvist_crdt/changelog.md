All notable changes to this project will be documented in this file. This changelog is managed by [monochange](https://github.com/monochange/monochange).

## [0.3.1](https://github.com/canvist/canvist/releases/tag/v0.3.1) (2026-12-12)

### Changed

- **No package-specific changes were recorded; `canvist_crdt` was updated to 0.3.1 as part of group `sdk`.**

## [0.3.0](https://github.com/canvist/canvist/releases/tag/v0.3.0) (2026-12-09)

### 🚀 Feature

- **Introduce `canvist_crdt`, the native CRDT engine for documents and canvas scenes.** Add `crates/canvist_crdt`, a `#![forbid(unsafe_code)]`, purpose-built CRDT core unifying document blocks and canvas scene nodes with Kleppmann's commutative movable tree, integer-prefix base-256 fractional indexing, UTF-8 native B+ tree FugueMax text with lossless `SplitMarker` slices and inline embeds, Peritext rich-text marks (including overlapping marks), unboxed scene property values, GC-safe compensating collaborative undo, deterministic columnar snapshots with on-demand lazy hydration, decode limits, and a scalable `canvist-sync` v1 wire protocol and dirty-delta awareness. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #281](https://github.com/canvist/canvist/pull/281)

#### Replace yrs with native canvist_crdt across document sync and Cloud

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #283](https://github.com/canvist/canvist/pull/283)

Replace `yrs` (`y-crdt`) completely across document collaboration (`canvist_collab`), headless collaboration (`canvist_headless`), desktop collaboration (`canvist_desktop`), and the multi-tenant sync relay (`canvist_cloud`) with the native `#![forbid(unsafe_code)]` `canvist_crdt` engine and `canvist-sync` v1 binary protocol.

- **Lossless concurrent split, move, and formatting:** `SplitMarker` splits preserve concurrent inserts, deletes, and Peritext marks in the split tail block; `MovableTree` moves preserve concurrent typing; Peritext mark undo/redo and inline embed undo/redo anchor accurately across concurrent edits.
- **Native UTF-8 & `O(changed_peers)` presence:** eliminates UTF-8 ↔ UTF-16 offset conversion and replaces JSON awareness re-serialization with binary `WireAnchor` carets that follow across block splits.
- **Hardened relay & zero `yrs` dependency:** `canvist_cloud` validates `CVDL`/`CVSN` frames with `DecodeLimits::relay_default()`, handles causal out-of-order updates natively inside `CrdtDoc`, and removes `yrs` (along with the unmaintained `smallstr` / `RUSTSEC-2026-0215` advisory) from the workspace.
- **Document benchmarks (`yrs 0.28` → `canvist_crdt`):**
  - `encode_keystroke` (100 / 10k / 100k paragraphs): `2.75 µs → 966 ns` (2.85×), `2.73 µs → 924 ns` (2.96×), `3.02 µs → 1.09 µs` (2.77×)
  - `apply_remote_keystroke` (100 / 10k / 100k paragraphs): `3.36 µs → 1.21 µs` (2.77×), `3.77 µs → 1.00 µs` (3.76×), `4.23 µs → 1.10 µs` (3.85×)
  - `initial_load` (10,000 paragraphs): `77.31 ms → 31.23 ms fastest / 40.73 ms median` (1.9×–2.5× faster eager load; 3.33 ms / 23× lazy viewport load in `canvist_crdt`)

###### Migration

Replace `canvist_collab::yrs` and `Framing::YWebsocket` / `Framing::Hocuspocus` with `canvist_crdt` and `Framing::Direct` / `Framing::Multiplexed`:

```rust
use canvist_collab::{Binding, Framing, Presence, SyncSession};

let binding = Binding::with_client_id(schema, 1)?;
let presence = Presence::new(&binding);
let session = SyncSession::new(binding, presence, Framing::Direct);
```

- **Migrate canvas scene collaboration (`SceneBinding`) to native `canvist_crdt`.** Reimplement `canvist_collab::SceneBinding` on top of `canvist_crdt::CrdtDoc` with incremental `ChangeSet` tracking, Kleppmann's commutative movable tree, unboxed hot property slots (`Transform`, `Size`, `Opacity`, `Visible`, `Locked`, `Clip`, `Name`, `Radius`), reusable native text-frame mirroring, deterministic byte-identical snapshots, and GC-safe compensating collaborative undo — eliminating `yrs`'s `skip_gc: true` drag memory leak and improving scene collaboration performance by 1.9x to 15.7x across all hot paths. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #289](https://github.com/canvist/canvist/pull/289)

### 🐛 Fixed

- **Drop a `CrdtDoc`'s pending queue on demand.** `CrdtDoc::discard_pending()` discards every operation still waiting in the causal pending queue without integrating it and returns how many were dropped. Document content, version vector, and undo history are untouched, and clients resend what was dropped on their next sync exchange. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #294](https://github.com/canvist/canvist/pull/294)
- **Make snapshot and property intake independent of key order.** Snapshot decoding for the stream directory, node named properties, and node fast properties now collects entries first, sorts once by key with original position as tie-breaker, and keeps the last entry for each repeated key instead of inserting into a sorted vector one entry at a time or trusting wire order. `TreeNode::named_props` and `TreeNode::fast_props` now use one `SortedProps` collection on every target: loads build it from the decoder's already-sorted vector with no allocation of its own, lookups stay logarithmic, and inserting fresh keys moves a bounded number of entries whatever order they arrive in. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #295](https://github.com/canvist/canvist/pull/295)

#### Harden `canvist_crdt` and `canvist_cloud` for multi-agent swarms and high fanout

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #285](https://github.com/canvist/canvist/pull/285)

- Prune unreferenced ephemeral peer IDs from `PeerTable` and `DenseVersionVector` during `CrdtDoc::compact_epoch()` (re-anchoring purged origins cleanly) and add allocation-free `canvist_crdt::protocol::encoded_presence_size()`.
- Replace `O(N)` scans in `canvist_cloud`'s `AwarenessTable` (`owned_by` / `remove_peer`) with an `O(1)` `by_owner` index and bound greeting awareness snapshots (`2,048` entries / `256 KiB`).
- Raise `Room` `FANOUT_CAPACITY` and `MAX_RETAINED_UPDATES` to `1,024`, share lazy-invalidated `Arc<[u8]>` greeting/snapshot frames zero-copy across concurrent joiners, release the room lock before presence fanout, add `Room::apply_batch` for coalesced multi-agent bursts, and run `compact_gc()` / `compact_epoch()` during compaction.

- **Enforce a remote clock ceiling in `canvist_crdt`.** Refuse remote delta operations and snapshots whose logical clock or clock span reaches or exceeds `REMOTE_CLOCK_CEILING` before mutating document state, and widen `Run::contains_op` range checks to `u64` so runs at the top of the clock range cannot become invisible to `find_op`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #297](https://github.com/canvist/canvist/pull/297)

#### Native CRDT ergonomics across Rust, WASM, TypeScript, Dart, Flutter, and UniFFI

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #284](https://github.com/canvist/canvist/pull/284)

Expose uniform, idiomatic native CRDT APIs across every downstream language binding after migrating off `yrs`:

- **Rust (`canvist`, `canvist_headless`, `canvist_ffi`):** re-export `canvist::crdt` behind the `collab` feature, add `SceneEngine::from_state` matching `Engine::from_state`, and update UniFFI (`canvist_ffi`) Swift/Kotlin bindings and docs for `canvist_crdt` and `canvist-sync` v1.
- **WASM & TypeScript (`@canvist/collab`, `@canvist/scene`, `@canvist/web`, `@canvist/core`):** add `fromState`, `joinMessage`, and `joinSync` on `CollabEngine`, add `fromState` on `SceneEngine` (keeping `fromYjs` as a deprecated alias), fix `@canvist/web`'s `randomClientId()` to guarantee non-zero `PeerId`s, and drop `yjs` / `y-protocols` / `y-websocket` / `lib0` devDependencies and test harnesses.
- **Dart & Flutter (`dart:canvist`, `canvist_flutter`):** add `Engine.fromState`, `Engine.joinMessage()`, and `Engine.joinSync()` matching Rust and TypeScript ergonomics, keeping `fromYjs` as a `@Deprecated` alias.
- **WASM32 cleanup (`canvist_crdt`):** box `RemovedInline::Embed`'s `Value` payload to shrink the enum and eliminate `variant-size-differences` on `wasm32-unknown-unknown`.

#### Shrink CRDT and collaboration WASM footprint without sacrificing native speed

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #290](https://github.com/canvist/canvist/pull/290)

- Added target-specialized `canvist_crdt::sort` (delegating to `std` on native and a type-erased in-place heapsort on `wasm32`) and compact `wasm32` backends for `TextStream::op_index` and `MovableTree::children` while preserving full `BTreeMap`/`BTreeSet` asymptotics on native targets.
- Replaced `TreeNode::named_props`, `LazySnapshot::stream_ranges`, `BlockMap` split-tail maps, snapshot active-peer sets, and `BTreeMap::from_iter` calls with sorted vectors and direct inserts, boxed `RunKind::Embed` attributes, and replaced `to_lowercase()` in ASCII history key matching with `eq_ignore_ascii_case`.
- Reduced `canvist_headless_wasm` (`collab`) by 62.0 KiB raw (-20.6 KiB gzip) and `canvist_web` (`collab`) by 58.2 KiB raw (-18.0 KiB gzip) on stable Rust with zero public API changes.
