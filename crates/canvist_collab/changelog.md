All notable changes to this project will be documented in this file. This changelog is managed by [monochange](https://github.com/monochange/monochange).

## [0.3.1](https://github.com/canvist/canvist/releases/tag/v0.3.1) (2026-12-14)

<details>
<summary><strong>⚡ Performance</strong></summary>

#### Faster document editing, CRDT sync, and streaming Markdown/HTML/JSON exports

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #315](https://github.com/canvist/canvist/pull/315)

Removes allocations and quadratic work from the core editing, CRDT, collaboration, and clipboard export paths.

##### What changed

- **Streaming exports:** Markdown export is about 78% faster, HTML about 49%, and JSON about 24% by streaming directly instead of building intermediate trees.
- **Core & model:** inline `TouchedBlocks`, `blocks_between` range traversal, cached `after_updaters`, `Vec`-backed savepoints, inline capture slots in `mini_regex`, and ASCII fast paths.
- **CRDT & collab:** `Vec`-backed `Value::Map` and `FastProps`, boxed `Value::Transform`, zero-copy snapshot decoding, raw-byte `merge_deltas` splicing, and `O(N)` reconcile skipping unchanged blocks.

#### Speed up CRDT snapshots, lazy hydration, pending queue, drags, and remote splits

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #320](https://github.com/canvist/canvist/pull/320)

Eliminates full-document reconciliation on targeted remote structural edits in `canvist_collab` (up to 485x faster on 10k-paragraph splits), fixes a local equal-`FracKey` collision desync in `DocWriter`, shrinks the binary decoder's error path in WebAssembly, and removes quadratic and per-stream allocation bottlenecks across `canvist_crdt`.

##### What changed

- **Incremental structural reconciliation (`canvist_collab`):** Added an `O(log siblings)` incremental structural fast path (`crdt_doc::incremental`) for single-node remote splits, inserts, and deletions using `MovableTree::prev_sibling` instead of rebuilding full-document `DesiredCollector` hash maps (`apply_remote_structural_split/10000`: 3.78 ms -> 7.79 us, 485x faster; `/100`: 18.2 us -> 3.20 us, 5.7x faster).
- **Equal-`FracKey` collision fix (`canvist_collab`):** `DocWriter::ensure_gap_before` disambiguates colliding same-key sibling runs before local insert, split, or move operations so local documents stay strictly aligned with CRDT order, and `MovableTree::insert_node_recording` surfaces replayed move-log effects into `ChangeSet::nodes`.
- **CRDT hydration, snapshot codec, pending queue, and drag coalescing (`canvist_crdt`):**
  - `LazySnapshot::hydrate_stream` keeps `stream_ranges` immutable and tracks `unhydrated_count` instead of `O(N)` `Vec::remove(idx)` (`lazy_hydrate_1000_of_10k`: 13.27 ms -> 5.41 ms, 2.45x faster).
  - `write_stream_directory` reuses a single scratch buffer across streams with a zero-copy fast path for single-run live text streams, and `TextStream::from_decoded` moves single-leaf runs directly without reallocating (`initial_load_10k_lazy_viewport_30`: 3.87 ms -> 3.49 ms).
  - `CrdtDoc::apply_update` batches `drain_pending` once per frame with a reused scratch buffer (`out_of_order_pending_burst`: 2.30 ms -> 356 us, 6.45x faster).
  - `CrdtDoc::set_prop` and `UndoHistory` skip `old_value` cloning on untracked or coalesced writes and reuse `Value::Transform` storage in place (`scene_drag_1000_frames_in_10k_nodes`: 398 us -> 254–299 us).
  - `codec::Reader` stores `CrdtError` via a cold path and returns a zero-sized `ReadError` internally, deduplicating frame header checks and cutting `@canvist/collab` raw WASM size below baseline while avoiding stack-spilled error copies.
- **Benchmarks & budgets:** Registered `canvist_crdt` `crdt` in `tools/bench/speed.json`, added `encode_snapshot_10k`, `lazy_hydrate_1000_of_10k`, `out_of_order_pending_burst`, and `apply_remote_structural_split` benchmarks, and tightened stale `@canvist/collab` WASM budgets in `tools/bench/size.json` (`1.23 MB / 480 KB` -> `715 KB / 282 KB` document, `1.43 MB / 600 KB` -> `980 KB / 380 KB` full).

</details>

## [0.3.0](https://github.com/canvist/canvist/releases/tag/v0.3.0) (2026-12-09)

### 💥 Breaking Change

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

### 🚀 Feature

- **Migrate canvas scene collaboration (`SceneBinding`) to native `canvist_crdt`.** Reimplement `canvist_collab::SceneBinding` on top of `canvist_crdt::CrdtDoc` with incremental `ChangeSet` tracking, Kleppmann's commutative movable tree, unboxed hot property slots (`Transform`, `Size`, `Opacity`, `Visible`, `Locked`, `Clip`, `Name`, `Radius`), reusable native text-frame mirroring, deterministic byte-identical snapshots, and GC-safe compensating collaborative undo — eliminating `yrs`'s `skip_gc: true` drag memory leak and improving scene collaboration performance by 1.9x to 15.7x across all hot paths. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #289](https://github.com/canvist/canvist/pull/289)

### 🐛 Fixed

#### Bound what untrusted scene input can ask for

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #301](https://github.com/canvist/canvist/pull/301)

- Added `canvist_scene::MAX_SCENE_DEPTH` (128 levels). Scene JSON, `InsertNodes` steps, and moves now refuse a parent chain deeper than it, so a malformed or hostile scene file can no longer walk the index build and paint recursion off the call stack. Collaborative updates go through the same step validation.
- Added `canvist_scene::MAX_POLYGON_POINTS` (4096). A polygon shape with more points than that is refused by the existing out-of-range property validation, wherever it comes from, and `canvist_canvas`'s polygon geometry clamps the corner count and saturates a star's doubled corner count, so a caller that bypasses validation cannot overflow the count or grow one path past the limit.

#### Shrink CRDT and collaboration WASM footprint without sacrificing native speed

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #290](https://github.com/canvist/canvist/pull/290)

- Added target-specialized `canvist_crdt::sort` (delegating to `std` on native and a type-erased in-place heapsort on `wasm32`) and compact `wasm32` backends for `TextStream::op_index` and `MovableTree::children` while preserving full `BTreeMap`/`BTreeSet` asymptotics on native targets.
- Replaced `TreeNode::named_props`, `LazySnapshot::stream_ranges`, `BlockMap` split-tail maps, snapshot active-peer sets, and `BTreeMap::from_iter` calls with sorted vectors and direct inserts, boxed `RunKind::Embed` attributes, and replaced `to_lowercase()` in ASCII history key matching with `eq_ignore_ascii_case`.
- Reduced `canvist_headless_wasm` (`collab`) by 62.0 KiB raw (-20.6 KiB gzip) and `canvist_web` (`collab`) by 58.2 KiB raw (-18.0 KiB gzip) on stable Rust with zero public API changes.

<details>
<summary><strong>⚡ Performance</strong></summary>

#### Reduce latency, WASM bundle sizes, and bytes transferred across the workspace

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #279](https://github.com/canvist/canvist/pull/279)

- **Core, layout, collab, FFI, and scene latency:** eliminated per-keystroke allocations and full-document rescans across `canvist_model`, `canvist_core`, `canvist_layout`, `canvist_collab`, `canvist_ffi`, `canvist_headless`, `canvist_paint`, `canvist_canvas`, `canvist_scene`, and `canvist_desktop` (Fenwick-tree `TextIndex`, incremental wrap and scroll caches, pre-indexed keymaps, fast JSON/HTML/Markdown codecs, and compact PikeVM regex matching).
- **WASM bundle minimization:** replaced `core::fmt` float formatting/parsing tables, drift-sort monomorphizations, `serde_json/std`, and small hash maps across WASM crates with table-free helpers and compact arrays, switched `@canvist/canvas` to `--profile wasm-release` with `--cfg canvist_omit_docs`, and reduced `@canvist/web` WASM from 910 KB raw (356.8 KB gz / 282.7 KB br) to 783.8 KB raw (312.2 KB gz / 246.5 KB br) and the Vite app bundle from 371.0 KB gz to 326.8 KB gz.
- **Website and services:** pinned the Bricolage display font axis (`-23.7 KB` per page), removed the `/playground` boot waterfall (`-47.4%` editor-ready latency), and cut allocation and serialization overhead in `canvist_cloud` and `canvist_dictation_relay`.
- **PR regression gates:** re-enabled `bench / speed` and `bench / bundle size` on pull requests and tightened the WASM bundle budgets in `tools/bench/size.json` and `packages/canvist-web/package.json`.

</details>

## [0.2.2](https://github.com/canvist/canvist/releases/tag/v0.2.2) (2026-11-25)

### Changed

- **No package-specific changes were recorded; `canvist_collab` was updated to 0.2.2 as part of group `sdk`.**

## [0.2.1](https://github.com/canvist/canvist/releases/tag/v0.2.1) (2026-11-07)

### Changed

- **No package-specific changes were recorded; `canvist_collab` was updated to 0.2.1 as part of group `sdk`.**

## [0.2.0](https://github.com/canvist/canvist/releases/tag/v0.2.0) (2026-11-04)

### 💥 Breaking Change

#### Bound collaborative block tree nesting

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #224](https://github.com/canvist/canvist/pull/224)

Reject collaborative block trees deeper than 64 levels before recursive mirroring can exhaust the native or WebAssembly stack. The limit counts existing ancestors during incremental updates and also covers full reads and hidden subtrees. Rejection leaves the model unchanged; after a correcting update the binding rebuilds from the bounded shared state.

`canvist_collab` adds `MAX_BLOCK_DEPTH` and `CollabError::BlockDepthLimit`. Exhaustive matches on `CollabError` must handle the new variant. JavaScript callers receive the existing `collab` error code.

```rust
use canvist_collab::CollabError;
use canvist_collab::MAX_BLOCK_DEPTH;

assert_eq!(
	CollabError::BlockDepthLimit.to_string(),
	format!("shared block nesting exceeds the limit of {MAX_BLOCK_DEPTH} levels"),
);
```

### 🚀 Feature

#### Collaborate on canvas scenes with `SceneBinding`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #131](https://github.com/canvist/canvist/pull/131)

A new `scene` feature adds `SceneBinding`, which mirrors `canvist_scene` steps to a Yjs document and back with the same guarantees as the document binding: exact collaborative undo of your own changes, reordering of updates that arrive early, and convergence however updates interleave.

- Each node is a `Y.Map` in one flat `"nodes"` map. Its position is an atomic `[parent, key, clock, client, previousParent]` register, and each property is its own last-writer-wins entry.
- Text frames keep their text inside the scene's Yjs document, in exactly the document binding's shape, so creating a frame with its first paragraph is one atomic change.
- Orphans, unknown types, and nodes their parent rejects are hidden but kept. When concurrent moves form a cycle, the later move loses.
- The block binding's mirror is split from its Yjs document so both bindings share it. `Binding`'s API is unchanged.

`canvist_scene` gains `Transaction::text_external`, which applies a collaborator's text change to a text frame through the frame's own document, and `Prop::fits`, which checks a property value against a node kind.

#### Add `canvist_cloud`, starting with Sync: a multi-tenant y-sync relay

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #116](https://github.com/canvist/canvist/pull/116)

- Stock `y-websocket` and Hocuspocus clients connect to `/v1/sync/{document}` and `/v1/hocuspocus`, with presence, read-only sessions, and per-document access from short-lived HS256 tokens that API keys mint.
- Documents persist to Postgres as merged Yjs updates, compact into snapshots, and leave memory once idle. Updates that write outside the `blocks` root or put bare values in it are refused.
- Debounced, signed `document.updated` webhooks; REST endpoints to list, read, write, and delete documents; health and readiness probes; and a graceful shutdown that persists every room.
- `canvist_collab::Reorder` is now public, so hosts with a bare yrs document apply out-of-order updates safely.

#### Add `canvist_collab`, the Yjs collaboration binding for `canvist_model` documents

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #89](https://github.com/canvist/canvist/pull/89)

- `Binding` translates committed steps into yrs operations (UTF-8 offsets become UTF-16) and remote yrs events into steps, with no tree diffing. A keystroke costs about 2 µs each way, independent of document size.
- A documented Yjs schema (`Y.Map` blocks, `Y.Text` with marks as formatting and embeds as values, nested `Y.Array`s) that JavaScript Yjs peers read and write directly.
- Out-of-order and duplicate updates converge: updates wait until what they build on arrives, working around yrs 0.27–0.28 integrating them early.
- Blocks that break the schema are hidden, not deleted, and reappear once valid. Concurrent moves of one block keep the copy with the smallest yrs item id.
- Shared undo and redo through a yrs `UndoManager` scoped to local changes, with explicit step grouping.
- Property tests for 2- and 4-peer convergence under reordered and duplicated delivery, a Deno test against JavaScript `yjs`, measurements of concurrent-split behaviour, and `divan` benchmarks.

#### Add syncing, presence, and a swappable history trait to `canvist_collab`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #96](https://github.com/canvist/canvist/pull/96)

- `SyncSession` speaks the y-sync protocol (sync step 1 and 2, updates, awareness) over any transport, framed for y-websocket servers or for Hocuspocus, including its authentication step.
- `Presence` publishes the local user and selection through Yjs awareness as relative positions, in y-prosemirror's state shape, and resolves other peers' carets into `Collaborator`s.
- `History` is the trait an editor uses for undo; `Binding` implements it with a yrs `UndoManager` that only undoes local changes.
- Tests sync through a yrs relay server and through a real Hocuspocus server with a JavaScript `HocuspocusProvider`, carets included.

#### Add `canvist_headless`, the document model and editing engine with no UI

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #108](https://github.com/canvist/canvist/pull/108)

Add `canvist_headless`, the canvist document model and editing engine with no UI, for servers, scripts, and tests.

- `Engine` registers extensions once (with typed handles) and is `Send + Sync`; each `Doc` is `Send`. Load and export ProseMirror/TipTap JSON, HTML, Markdown, and plain text, run typed or named commands against explicit selections, answer queries, paste, undo, and take `Snapshot`s.
- `Position` addresses text by block path and UTF-16 offset, the same in every language. `ErrorCode` gives every failure a stable name.
- The `collab` feature makes a `Doc` a Yjs peer and a y-sync server endpoint (`receive_sync` returns the reply and what to relay), and `validate` reports shared content the schema rejects. The `ssr` feature adds a `Renderer` for HTML and SVG through `canvist_layout` and `parley` with a bundled font. The default build has neither.
- `conformance/` holds language-neutral fixtures (input, operation script, expected output) that every binding runs; the Rust runner passes all 30.
- `canvist_core`: `Editor::apply_external` and `EditorState::apply_external` let a collaboration binding change the editor's own document, so a shared document is held once.
- `canvist_collab`: `Binding::rejected_blocks` counts shared items the schema hides, and the `sync` feature makes `Binding` and `SyncSession` `Send + Sync`.

#### Add mentions, hashtags, and emoji on a shared suggestion system

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #166](https://github.com/canvist/canvist/pull/166)

Three extensions, each behind its own Cargo feature and part of `full`, share one suggestion engine, like TipTap's Suggestion utility and Remirror's suggesters. Typing `@`, `#`, or `:` after a space starts a suggestion. A `…Suggestion` query reports `{ char, query }`, a command replaces the trigger with the pick and a space, and Escape or a dismiss command hides it until the trigger is typed again.

- `Mention`: TipTap's `mention` embed with `id`, `label`, and `mentionSuggestionChar`, plus `insertMention`, `dismissMentionSuggestion`, and `mentionSuggestion`. Backspace after a mention turns it back into its trigger.
- `Hashtag`: a `hashtag` mark with a `tag`, marked as you type and paste, with `insertHashtag`, `dismissHashtagSuggestion`, `hashtagSuggestion`, and a `hashtags` list query.
- `Emoji`: TipTap's `emoji` embed with `name`, plus canvist's `emoji` attribute holding the character. It covers GitHub's 1,870 gemoji, `:shortcode:` as you type, `setEmoji`, `dismissEmojiSuggestion`, `emojiSuggestion`, and `searchEmoji({ query, limit })`.

Supporting changes:

- `canvist_model`: `Value::Map` holds nested attributes. JSON objects in attributes become maps instead of `null`, and they round-trip.
- `canvist_core`: `ValueType::List` and `ValueType::Record` describe structured query answers. Bindings generate typed lists and records from them.
- `canvist_collab`: maps in attributes travel through Yjs instead of being dropped.
- `canvist_layout`: `EmbedStyle::Label` gains a `fallback` attribute, drawn when the label's attribute is missing: after the prefix, or as `:value:` without one. The StarterKit theme draws an emoji without its character as `:name:` and a mention without a label as `@id`, as every export does. Code that builds a `Label` literally must set `fallback`.
- `canvist_headless`: query and command arguments accept JSON objects.
- Clipboard: HTML reads and writes TipTap's mention and emoji spans and canvist's hashtag spans. A mention without a label reads back without one. Plain text and Markdown write what a mention or emoji shows.
- `@canvist/headless` types list and record answers. The Dart `canvist` package answers with typed records, such as `({String char, String query})`, and its queries take arguments.

The `@canvist/web` bundle budget moves to 356,000 gzipped bytes and its wasm budget to 342,000, for JSON object and list values and list and record argument types, which every host runs.

The StarterKit theme's mention rule moves behind `canvist_layout`'s `theme-extensions` feature, beside the emoji rule, so hosts that compile only the StarterKit, such as `@canvist/web`, carry neither.

The Dart package's Flutter editor views turn on `canvist_layout`'s `theme-extensions` feature, so they style the extensions the package ships.

### 🐛 Fixed

#### Fix three ways collaborating peers' documents could diverge

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #135](https://github.com/canvist/canvist/pull/135)

- A block copy that loses its id to a concurrently moved copy is now evicted from where it sits in the shared array, not from its old place in the model. Blocks inserted after it in the same update used to land out of order on the receiving peer.
- A hidden copy of a block, such as one inside a list that no longer allows it, no longer claims the block's id when reading a document from scratch. `Binding::document` used to hide the shown copy and delete it from the shared document.
- `Reorder::take_ready` is replaced by `Reorder::take_next`, which releases one update at a time against the document's current state vector. An update that yrs keeps pending, because it is inserted next to another client's item that has not arrived, no longer lets that client's later updates overtake it. The binding and canvist Sync rooms both apply updates this way.

- **Move the repository to canvist/canvist.** canvist now lives at [github.com/canvist/canvist](https://github.com/canvist/canvist). Every repository, documentation, and badge link points there, the npm packages declare their repository, homepage, and issue tracker (with support@canvist.dev), and the release workflows run for the `canvist` organisation. The website footer has a Contact link to support@canvist.dev. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #148](https://github.com/canvist/canvist/pull/148)
