All notable changes to this project will be documented in this file. This changelog is managed by [monochange](https://github.com/monochange/monochange).

## [0.3.1](https://github.com/canvist/canvist/releases/tag/v0.3.1) (2026-12-14)

<details>
<summary><strong>⚡ Performance</strong></summary>

#### Speed up canvas painting, R-tree culling, scene JSON, layout runs, and desktop frames

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #323](https://github.com/canvist/canvist/pull/323)

Removes quadratic index updates and post-edit paint-order cliffs on large scenes, adds R-tree zoomed-in viewport culling in `canvist_paint`, replaces `BezPath::to_svg` + `new Path2D` in Canvas2D with native rect/rounded-rect primitives and state caching, streams `Scene::to_json_string` without intermediate `serde_json::Value` trees, coalesces contiguous display-list text runs and decorations, and removes full-pixmap clones and display-list rebuilds on desktop caret blinks.

##### What changed

- **Canvas2D painter (`canvist_canvas_wasm`):** Implemented `Painter::{fill_rect, stroke_rect, fill_rounded_rect, stroke_rounded_rect, push_layer_rect}` and shadow drawing with native `fillRect`, `strokeRect`, `rect`, and `roundRect` (with `BezPath` fallback), added a `Canvas2dState` stack across `save`/`restore`/`reset` to skip redundant JS context property writes, and formatted hex colours on the stack (`format_hex_rgba`).
- **Scene index & hit testing (`canvist_canvas`):** Replaced the `O(N^2)` parent-only batch check in `SceneIndex::changed` with linear-time deduping (`bulk_apply_insert`: 1.09 ms at 1k, 17.7 ms at 10k), added lazy `OnceLock<FxHashMap<NodeId, u32>>` paint-order caching (`PaintOrder`) so large scenes keep `O(1)` rank lookup after edits (`marquee_after_insert/10000`: 61.5 us, matching fresh `marquee/10000` at 61.4 us), and skipped rank lookup in `hit::topmost` when at most one candidate hits.
- **Viewport culling (`canvist_paint`):** Added zoomed-in R-tree culling (`walk_rtree`) in `paint_page` when a page has >= 256 children and the visible viewport covers less than half of the page extent, sorting only visible top-level subtrees by `SceneIndex::paint_order` (`walk_zoomed_in/10000`: 65.1 us vs 4.21 ms full walk, 65x faster).
- **Streaming scene JSON (`canvist_scene`, `canvist_headless`, `canvist_headless_wasm`, `canvist_canvas_wasm`):** Added `Scene::to_json_string` writing directly to a pre-sized `String` in exact canonical alphabetical key order without building `serde_json::Value`/`BTreeMap` trees (`to_json_string/1000`: 485 us vs 3.71 ms `to_json`, 7.6x faster; `/10000`: 8.74 ms vs 80.4 ms, 9.2x faster), wired into `SceneDoc::to_json_string`, `WasmSceneDoc::to_json`, and `CanvasApp::scene_json`.
- **Display-list run & decoration coalescing (`canvist_layout`):** Coalesced contiguous same-style plain LTR text pieces before `Arc::clone` (guarding justified soft lines so widened space advances stay intact) and merged contiguous identical decorations (`display_list_viewport`: 8.16 us -> 6.51 us, -20.2%; starter-kit SVG output 8,166 B -> 5,845 B, -28.4%).
- **Desktop editor (`canvist_desktop`):** Removed the ~10 MB `Pixmap::clone` on every `render_rgba8`/`render_png` call (`render_png`: 15.43 ms -> 14.03 ms median) and reused the cached `DisplayList` on caret-blink-only ticks via `sync_caret_item` (`caret_blink_frame/10000`: 397 ns).
- **Benchmarks & tests:** Added `canvas/marquee_after_insert`, `canvas/bulk_apply_insert`, `paint/walk_zoomed_in`, `scene/to_json_string`, and `desktop/caret_blink_frame` benchmarks plus parity tests for lazy paint order, zoomed-in R-tree culling, and byte-exact `to_json_string`.

#### Faster layout, scene, canvas, paint, desktop and a 34% smaller FFI library

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #316](https://github.com/canvist/canvist/pull/316)

Eliminates hot-path allocations and quadratic scans across layout, scene, canvas, paint, desktop, and headless crates, and adds a size-optimized `ffi-release` profile for native libraries.

##### What changed

- **Layout:** `O(N)` `apply_override`, LTR bidi skip, `row_slots` free-list, zero-alloc `DisplayList::damage`, `line_grapheme_metrics`, and flt2dec-free float formatting (-27% display list, -40% arrow keystroke).
- **Scene & canvas:** static empty `Arc`s, single-lookup `set_prop`, `insert_records_direct` (-62% bulk insert, -44% `from_json` chains), `Outline::Rect`, `paint_order`, in-place transform drag, and incremental text layout (-45–52% hit-testing).
- **Paint & desktop:** rect fast paths (-68% SVG export, -56% walk, -38% raster), boxed cached `CpuPainter`, and `O(G)` accessibility tree (-74%).
- **Native FFI & build tooling:** added `[profile.ffi-release]` (`opt-level = "s"`, `panic = "abort"`, `strip = "debuginfo"` + post-bindgen strip), reducing `libcanvist_ffi` by 33.8% gzipped (3.31 MB → 2.05 MB raw), removed duplicate bundled font registration, and updated Apple/Android/bench build scripts.

#### Stream JSON parsing, eliminate parser allocations, and optimize cloud sync ticks

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #326](https://github.com/canvist/canvist/pull/326)

Adds a zero-AST fast-path streaming ProseMirror JSON reader on native targets with fallback to `Document::from_json`, eliminates per-paragraph and per-token heap allocations across the Markdown and HTML clipboard parsers (including an `O(N^2)` unclosed-quote rescan in the HTML tokenizer), and cuts timer-wheel churn, clean-room tick locking, and post-compaction snapshot re-encodes in `canvist_cloud`.

##### What changed

- **Streaming ProseMirror JSON reader (`canvist_model`, `canvist_headless`):** Added `Document::from_json_str` with a native fast-path parser that streams ProseMirror/Canvist JSON directly from `&str` into `BlockTree` and `InlineText` without intermediate `serde_json::Value` trees or `BTreeMap`s, falling back to `serde_json::from_str` + `Document::from_json` for uncommon constructs, errors, and `wasm32` size constraints (`headless/load_json/100`: `191.1 µs -> 55.3 µs`, 3.5× faster; `headless/load_json/10000`: `56.05 ms -> 6.06 ms`, 9.3× faster).
- **Clipboard Markdown and HTML parsers (`canvist_extension_clipboard`):**
  - Added a single-pass plain-text fast path and bulk plain-run copy in `markdown_inline::parse_inline`, guarded `pipe_table` behind cached schema table support and pipe-byte presence (preserving compile-time `cfg!(feature = "table")` dead-code elimination), cached paragraph metadata on `tree::Builder`, and replaced per-block `fit_one` `Vec` allocations with a pre-sized `fit_into` accumulator (`headless/load_markdown/100`: `121.1 µs -> 43.1 µs`, 2.8× faster; `headless/load_markdown/10000`: `12.86 ms -> 4.67 ms`, 2.8× faster).
  - Borrowed lowercase tag names and entity-free text runs via `Cow<'a, str>` in `html_token`, eliminated `Vec<&str>` / `join(" ")` allocations on single-spaced HTML paragraphs in `html_read`, fixed `O(N^2)` unclosed-quote rescans in `html_token::Tokenizer::tag_end` via lazy DFA memoization (with a proportionality test), and short-circuited empty `style` attributes in `html_role` (`headless/load_html/100`: `114.4 µs -> 48.2 µs`, 2.4× faster; `headless/load_html/10000`: `14.49 ms -> 7.18 ms`, 2.0× faster).
- **Cloud sync service (`canvist_cloud`):**
  - Pinned a single reusable expiry `tokio::time::Sleep` across `hocuspocus::run` loop iterations, switched `Outbox::Frame` to `Bytes`, and short-circuited empty paused-document maps.
  - Added a lock-free `needs_tick` flag on `Room` so `Rooms::tick` skips clean active rooms without cloning `Arc<Room>` or acquiring room mutexes, populated `cached_full_step2` directly from freshly compacted snapshots via `protocol::step2_bytes`, and offloaded large pending update merges in `take_rows_async` to `spawn_blocking`.
- **Benchmarks & tests:** Added `headless/load_html/{100,10000}` benchmarks, streaming JSON fast-path & parity/error tests, HTML unclosed-quote linearity test, and cloud `needs_tick` / compaction cache tests.

#### Cut SSR/scene/canvas WASM sizes, add `@canvist/ssr/html`, and speed up FFI/mobile hosts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #325](https://github.com/canvist/canvist/pull/325)

Adds a lightweight `@canvist/ssr/html` entrypoint that omits `parley` and the bundled TTF (~3.4x smaller WASM for HTML-only SSR), deduplicates the bundled Atkinson Hyperlegible font via a single static slice and zero-copy `Blob` registration, trims unused `canvist_layout` extension features from starter-kit canvas/SSR builds, upgrades `canvist_ffi`'s `TextIndex` to an incremental chunked Fenwick tree, adds unchanged-frame and caret-blink fast paths in `canvist_ffi`, strips iOS static libraries in `platforms/apple/build.sh`, and optimizes CoreText and Android measurement and clip culling.

##### What changed

- **Lightweight `@canvist/ssr/html` entrypoint (`canvist_headless`, `canvist_headless_wasm`, `@canvist/ssr`):** Added `ssr-html` feature omitting `parley` and the bundled font (`@canvist/ssr/html` WASM: 451.6 KB raw / 179.2 KB gz vs 1.48 MB raw / 597.1 KB gz full — 70% smaller, 3.3x reduction), exported `@canvist/ssr/html` (`createHtmlRenderer`, `HtmlRenderer`, `loadHtmlRenderer`) with 100% test coverage.
- **Bundled font deduplication & unused feature trimming (`canvist_paint`, `canvist_layout`, `canvist_canvas`, `canvist_canvas_wasm`, `canvist_headless`, `canvist_desktop`):** Added `canvist_paint::bundled_font()` backed by a single `static` byte slice and `ParleyMeasurer::register_static_font` (zero-copy `Blob`, eliminating the duplicate 54 KB TTF copy in `@canvist/scene`), and gated `canvist_layout/{ink,kinetic,tables,theme-extensions}` on `canvist_headless/extras` (`@canvist/ssr wasm`: -15.6 KB gz; `@canvist/scene wasm`: -41.2 KB gz; `@canvist/canvas wasm`: -42.1 KB gz).
- **Incremental `TextIndex` & fast frames (`canvist_ffi`):** Upgraded `TextIndex` to a chunked slab + Fenwick tree (`CHUNK_TARGET = 16`, `CHUNK_MAX = 32`) with incremental `Split`, `Join`, `InsertBlocks`, and `RemoveBlocks` handling, deduplicated collapsed-caret offset lookups in `Session::selection`, and added `PaintedState` fast paths skipping `DisplayList` rebuilds on unchanged frames (4.2 us -> 68.9 ns, 61x) and caret-blink toggles (~1.5 us). Added `enter_and_join` and `caret_blink` benchmarks and registered `canvist_ffi/keystroke` in `tools/bench/speed.json`.
- **Apple & Android hosts (`platforms/apple`, `platforms/android`):** Added `strip -x` for iOS static libraries in `platforms/apple/build.sh`, an `O(N)` `CTRunGetAdvances` fast path in `CoreTextMeasurer.swift`, zero-allocation `isRtl` + reusable scratch buffers in `PaintMeasurer.kt`, and clip-bounds item culling in `DisplayPainter.kt` / `CanvistView.kt`.
- **Tightened budgets (`tools/bench/size.json`):** Added `@canvist/ssr html wasm` / `@canvist/ssr html JS` tracking and tightened stale gzip/raw budgets for `@canvist/ssr`, `@canvist/scene`, `@canvist/canvas`, and `libcanvist_ffi`.

</details>

## [0.3.0](https://github.com/canvist/canvist/releases/tag/v0.3.0) (2026-12-09)

### 🚀 Feature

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

#### Native CRDT ergonomics across Rust, WASM, TypeScript, Dart, Flutter, and UniFFI

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #284](https://github.com/canvist/canvist/pull/284)

Expose uniform, idiomatic native CRDT APIs across every downstream language binding after migrating off `yrs`:

- **Rust (`canvist`, `canvist_headless`, `canvist_ffi`):** re-export `canvist::crdt` behind the `collab` feature, add `SceneEngine::from_state` matching `Engine::from_state`, and update UniFFI (`canvist_ffi`) Swift/Kotlin bindings and docs for `canvist_crdt` and `canvist-sync` v1.
- **WASM & TypeScript (`@canvist/collab`, `@canvist/scene`, `@canvist/web`, `@canvist/core`):** add `fromState`, `joinMessage`, and `joinSync` on `CollabEngine`, add `fromState` on `SceneEngine` (keeping `fromYjs` as a deprecated alias), fix `@canvist/web`'s `randomClientId()` to guarantee non-zero `PeerId`s, and drop `yjs` / `y-protocols` / `y-websocket` / `lib0` devDependencies and test harnesses.
- **Dart & Flutter (`dart:canvist`, `canvist_flutter`):** add `Engine.fromState`, `Engine.joinMessage()`, and `Engine.joinSync()` matching Rust and TypeScript ergonomics, keeping `fromYjs` as a `@Deprecated` alias.
- **WASM32 cleanup (`canvist_crdt`):** box `RemovedInline::Embed`'s `Value` payload to shrink the enum and eliminate `variant-size-differences` on `wasm32-unknown-unknown`.

### 🐛 Fixed

#### Bound the raster sizes untrusted scene input can cause

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #299](https://github.com/canvist/canvist/pull/299)

- `CpuPainter::new` and `CpuPainter::reset` now refuse a raster of more than `MAX_RASTER_PIXELS` (33,554,432 pixels, 128 MiB as RGBA8) or a side beyond what `vello_cpu` renders (65,408 wide, 65,532 tall), returning `CpuError::TooLarge` instead of allocating an unbounded pixmap or panicking inside the rasteriser; `SceneDoc::export_png` surfaces the refusal as a `render` error.
- `SceneDoc::add_image` now counts an image's bytes with checked arithmetic and refuses a zero side, a side beyond the rasteriser's 16-bit image format, or a byte count beyond the raster budget's memory as `invalidArgs`; `Assets::insert_rgba8` keeps its documented panic with a checked length check, so a wrapping byte count can never store an image.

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

### 🚀 Feature

- **Markdown reveal: edit the Markdown of the formatting at the caret.** The new `markdownReveal` extension (in the full module) shows the Markdown of the formatting at the caret, as Typora and Obsidian do: `**` around bold text, a heading's `##`, a link's `[` and `](address)`, drawn faint and gone when the caret leaves. The arrow keys stop on both sides of the syntax, typing follows the side the caret is on, and Backspace or Delete over it deletes one of its characters: `**` becomes `*` (bold turns italic), and a heading's `##` becomes `#`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #250](https://github.com/canvist/canvist/pull/250)

### 🐛 Fixed

#### Fix bugs found reviewing every extension

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #252](https://github.com/canvist/canvist/pull/252)

- `linkHref` returned the first link of a selection spanning two different links; it is now null, like the other style queries. Typed URLs after `(`, `[`, `<`, or a quote now autolink, as pasted ones already did.
- Enter with text selected in a code block replaced the selection with a line break instead of splitting the block.
- Character and word counts no longer split a word or character where its marks change.
- `replace` treats a match selected backwards as the current match.
- `InkHandle::insert` clamps the height to 1 to 4000, as `insertInk` does.
- Comment thread text no longer includes a placeholder character for mentions.
- A suggestion no longer opens for one keystroke when its trigger sits 64 bytes back without white space before it.
- Enter in a details summary whose content starts with an image selects the image.
- Backspace after a mention keeps the mention's marks on the trigger character it leaves.
- `insertHashtag` with an empty tag does nothing.
- `TableHandle::insert` with zero rows or columns does nothing, as `insertTable` does.
- Pasted HTML: column and row spans are capped at 1000 and 65534, `>` inside a quoted attribute no longer ends the tag, and an uppercase `</SCRIPT>` no longer drops the rest of the paste.
- Markdown: link destinations escape `(`, `)`, `<`, `>` and `\`, and read back whole; image alt text no longer gains a backslash on each round trip; code fences are longer than any fence inside the code; links with unsafe schemes are written as plain text, as in HTML; and an ordered list starting at the largest number no longer overflows.

- **Bound table spans read from JSON.** A cell's `colspan` and `rowspan` from JSON, which a stored document or a collaborator supplies, sized the table's grid as given. The first structural edit in a table with `"colspan": 4294967296`, such as pressing Enter in a cell, built a grid of billions of slots and padded every other row to that width, and never finished. The table commands, the `tableCell` query, and the table repair after each edit now count spans up to the limits browsers apply, 1,000 columns and 65,534 rows, as pasted HTML already did. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #264](https://github.com/canvist/canvist/pull/264)
- **Keep video settings through HTML.** HTML wrote only a video's source and size, so exporting and reading back a document, or copying and pasting a video, lost a YouTube video's `start` and a Twitch video's `autoplay` and `muted`. The frame now carries `start="30"` as TipTap writes it, and `autoplay` and `muted` as boolean attributes, as `<audio>` does, and the reader takes them back. A video that starts from the beginning writes no `start`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #264](https://github.com/canvist/canvist/pull/264)

## [0.2.1](https://github.com/canvist/canvist/releases/tag/v0.2.1) (2026-11-07)

### 🚀 Feature

#### Conditional text: words that only some versions of a document keep

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #251](https://github.com/canvist/canvist/pull/251)

The new `conditional` extension (in the full module) adds the `conditional` mark, for text that belongs in some versions of a document and not others: a sentence for one audience, or the handle a person goes by on one network when one post goes to several. Its `when` attribute is the host's own string, such as `"instagram threads"`; canvist never reads it, and the host decides what it means when it renders or exports a version.

- `setConditional({ when })`, `toggleConditional({ when })` and `unsetConditional` work on selected text; `insertConditional({ when, text })` writes conditional text at the caret.
- `isConditional` and `conditionalWhen` read the selection.
- The mark is not inclusive, so text typed after a conditional run is ordinary text, and the StarterKit theme tints conditional text.
- HTML writes and reads `<span data-type="conditional" data-when="…">`; Markdown keeps only the text.

`canvist_core::commands::insert_inline` is now public: it inserts text and embeds that carry their own marks over the selection.

## [0.2.0](https://github.com/canvist/canvist/releases/tag/v0.2.0) (2026-11-04)

### 🚀 Feature

#### Export speed, counted instead of timed

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #196](https://github.com/canvist/canvist/pull/196)

The `bench / speed` check's headless export benchmarks now compare callgrind instruction counts instead of wall time. Their wall time on the Linux x86_64 runner measured where the linker placed the export hot loop: because the workspace links with LTO and one codegen unit, any code change could shift that loop to an address where the same instructions run slower, and which side won depended on the runner's CPU. Pull requests that never touched the export path moved the number between −26% and +35%, which is why its threshold had climbed to 40%.

Measured, not guessed: on one runner the divan binaries showed a revision 7% faster while a second build of the same sources showed it 13% slower, and callgrind counted the same instructions (within 0.2%) either way. The new `counts` bench suite, run under valgrind through gungraun (iai-callgrind's new name), reports exact counts that the same binary reproduces on every machine, so the `headless/export/*` threshold is gone and the 10% default applies. Wall time still gates every other suite, and the export budgets in the performance guide still bound wall time absolutely.

#### Add details, callouts, and math

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #175](https://github.com/canvist/canvist/pull/175)

Three block extensions, each behind its own Cargo feature and included in `full`:

- `Details` (`details`): TipTap's `details` block, holding a `detailsSummary` and a `detailsContent`, with an `open` attribute. Use `setDetails`, `unsetDetails`, `toggleDetailsOpen`, and the `detailsOpen` query. Enter in a summary opens the details and moves into the content; Backspace at the start of a summary unwraps the details, and no edit leaves a details without its summary or content. Layout draws a closed one as its summary beside a `▸` disclosure marker and lays out none of the hidden content.
- `Callout` (`callout`): Remirror's tinted box, with a `type` of `info`, `warning`, `error`, `success`, or `blank`. Use `toggleCallout`, `setCalloutType`, and the `calloutType` query. Typing `:::warning` at the start of a line makes one, and the StarterKit theme colours each type.
- `Mathematics` (`mathematics`): TipTap's `inlineMath` embed and `blockMath` block, holding LaTeX in `latex`. Use `insertInlineMath` and `insertBlockMath`, or type `$$x^2$$` and `$$$x^2$$$`. Layout draws inline LaTeX as its source and reserves a slot for block formulas, so the host can typeset them.

HTML reads and writes TipTap's markup:

- `<details>` with a `<summary>` and `<div data-type="detailsContent">`;
- `<div data-callout-type>`;
- `<span data-type="inline-math">` and `<div data-type="block-math">`, with the source in `data-latex`.

Markdown writes callouts as GitHub alerts (`> [!WARNING]`), details as GitHub's `<details>` HTML, and formulas as `$x$` and `$$` blocks, and reads all three back. A price such as `$5` stays text.

Server-rendered HTML marks a callout as a `role="note"` labelled with its type, which otherwise only its colour shows, and a block formula as `role="math"` labelled with its LaTeX.

#### Add ink drawings and kinetic type, drawn by the canvas itself

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #179](https://github.com/canvist/canvist/pull/179)

Two canvas-native extensions, each behind its own Cargo feature and included in `full`.

**`Ink` (`ink`)** adds `ink` blocks: freehand drawings in a space 1000 units wide and `height` units tall, scaled with their column.

- Strokes are `points` lists of `x, y` pairs with an optional `color` and `width`.
- Commands: `insertInk`, `addInkStroke`, `undoInkStroke`, and `clearInk`. Query: `inks`.
- Each stroke is one undo step and one Yjs update.
- HTML writes a `<figure data-type="ink" role="img" aria-label="Drawing">` with an SVG of the drawing and the strokes as JSON. Markdown writes the same HTML, and both read it back.

**`Kinetic` (`kinetic`)** adds the `kinetic` mark, whose `effect` is `wave`, `shake`, `pulse`, or `rainbow`.

- Commands: `setKinetic`, `toggleKinetic` (another effect switches to it), and `unsetKinetic`. Query: `kineticEffect`.
- HTML writes `<span data-kinetic="…">`. Markdown keeps the text.

`canvist_layout`:

- `DisplayItem::Stroke` is new, and the SVG renderer, `canvist_web`'s Canvas2D painter, and `canvist_paint` draw it with round caps and joins. A stroke holds a range of the new `DisplayList::points`, read with `DisplayList::stroke_points`, and its bounds, so no item but a text run owns memory and lists of text stay as fast to build as before.
- `LeafStyle::Ink` lays out drawings. `Motion` and `AttrBinding::Motion` set how text moves.
- `DisplayOptions::time` moves kinetic text glyph by glyph, and `DisplayList::animated` says when a later frame would differ. Without a time, text is still, as it should be for readers who prefer reduced motion.
- The HTML renderer draws ink as inline SVG in a figure named as an image, and animates kinetic text with CSS, off under `prefers-reduced-motion`.
- New default features `ink` and `kinetic` hold this code. `canvist_web` builds without them, as it does without `tables`.

`canvist_core`: `ValueType::sample` gives lists two items, so lists of pairs get valid samples.

`canvist_canvas` and `canvist_canvas_wasm` turn on `canvist_layout`'s new `ink` and `kinetic` features.

#### Dictation: drafts that show faint at the caret and settle into the document

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #229](https://github.com/canvist/canvist/pull/229)

Speech now becomes text the way people expect from live captions: the words still being said appear at the caret, rewrite themselves as the speech model changes its mind, and settle into the document once they're final.

`canvist_core` adds `Editor::dictate`, which takes each segment of speech as a `Transcript::Partial` or `Transcript::Final`. Provisional text never enters the document: it isn't sent to collaborators, saved, exported, or added to history. Final segments are inserted at the caret in segment order, each as its own undo step (`EditKind::Dictation`). Segments join the text around them with one space, except before punctuation and after opening brackets and quotes, and the first transcript replaces a selection as typing does. `EditorState::dictation` reports the draft (`Dictation::provisional`) and the text inserted a moment ago (`Dictation::settling`), mapped through every later change. `Editor::stop_dictation` drops the draft.

`canvist_layout` adds `DocumentLayout::set_provisional`, behind the new `provisional` feature (on by default; the browser editor turns layout's defaults off, so it carries none of it). The block holding the draft is laid out with it inserted, so the text after it reflows as it will once the text is final, while every query (hit testing, carets, selections, line navigation, slots, and line ranges) stays in document offsets. A caret where the draft sits shows after it. The draft is drawn at 45% opacity and breathes gently while the animation clock runs. `DisplayOptions::settling` fades newly final text into ink over 450 ms. Without a clock, as for reduced motion, the draft is steady and final text is solid at once.

`canvist_headless` adds `Doc::stop_dictation`.

`canvist_ffi` adds `Editor.dictate(segment, text, isFinal)`, `stopDictation()`, and `dictationDraft()` for the iOS and Android bindings, `EditorChange.dictation`, and `Editor.setAnimations` with `Frame.animated`, so a view that asks for a frame on each display refresh animates drafts, settling text, and kinetic text. Animations are off until the view turns them on.

Revising a draft relays out its paragraph in about 29 µs in a 10,000-paragraph document, and a native frame after a revision takes about 30 µs.

#### Add find and replace, a table of contents, comments, block moves, and clear formatting

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #178](https://github.com/canvist/canvist/pull/178)

Five document tools, each behind its own Cargo feature and included in `full`:

- **`FindAndReplace` (`findAndReplace`).** `setSearchTerm`, `setCaseSensitive`, `nextSearchResult`, `previousSearchResult`, `replace`, `replaceAll`, and the `searchResults` query.
  - The term lives in the editor's settings, outside the document and its history.
  - Matching ignores case unless asked not to.
  - `replaceAll` is one undo step.
- **`TableOfContents` (`tableOfContents`).** The `tableOfContents` query lists headings with their level, text, outline number, and the one the selection is under. `goToHeading` moves the caret to one.
- **`Comments` (`comments`).** A `comment` mark whose `threads` attribute lists thread ids, so comments can overlap.
  - Commands: `setComment` and `unsetComment`. Queries: `activeComments` and `comments`.
  - HTML writes `<span data-type="comment" data-threads="…">`.
  - The StarterKit theme tints commented text.
- **`DragHandle` (`dragHandle`).** `moveBlockUp` and `moveBlockDown` (Alt-↑ and Alt-↓), and `moveBlocksTo` for drops. They move the blocks a text or block selection covers, such as a selected horizontal rule. A block alone in its container moves its container.
- **`ClearFormatting` (`clearFormatting`).** `unsetAllMarks`, `clearNodes` (paragraphs, lifted out of quotes and lists), and `clearFormatting` on `Mod-\`.

#### Add text alignment, typography, character count, and placeholders

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #159](https://github.com/canvist/canvist/pull/159)

Four editing extensions beyond the StarterKit, each behind its own Cargo feature in `canvist_extensions` and part of `full`:

- `TextAlign`: a `textAlign` attribute on paragraphs and headings, with `setTextAlign`, `toggleTextAlign`, `unsetTextAlign`, a `textAlign` query, and `Mod-Shift-l`, `e`, `r`, and `j`. HTML reads and writes TipTap's `style="text-align: …"`.
- `Typography`: TipTap's 22 smart punctuation rules plus Remirror's `<->`, configurable with `without` and `with_output`. Rules that end in a digit fire on the space or punctuation after them.
- `CharacterCount`: `characters` (grapheme clusters), `words`, and `characterLimit` queries, and `setCharacterLimit`. Edits that would go past the limit don't apply.
- `Placeholder`: hint text for empty blocks, with TipTap's `showOnlyCurrent` and `includeChildren`, a `placeholder` query, and `setPlaceholder`.

`canvist_extensions::extras()` lists every extension beyond the StarterKit with its default configuration.

Supporting changes:

- `canvist_core`:
  - `Extension::update_filters` lets an extension refuse a local update after its fix-ups, like TipTap's `filterTransaction`. The update is undone, the command reports that it did not apply, and `Editor::can` answers the same way. The filters are collected when the editor is built, so an editor whose extensions have none pays nothing per update.
  - `EditorState::settings`, `EditorTransaction::set_setting`, and `commands::set_setting` keep per-editor values such as a limit or placeholder text outside the document, its history, and collaboration. Dry runs restore them.
  - Extension metadata now lists only the nodes the built schema has.
  - `InputRule::on` names the typed characters that can complete a rule whose pattern ends in a group or class, so it doesn't run on every punctuation keystroke.
  - Input rules no longer panic when their 64-byte look-back starts inside a multi-byte character, which `**bold**` after a line of `€` or CJK text could trigger.
- `canvist_layout`:
  - Lines align to a block's `textAlign` attribute: left, centre, right, or justified by widening spaces. Server-rendered HTML writes the matching `text-align`.
  - A row now rereads its `dir` and `textAlign` attributes when the block changes. Before, changing `dir` kept the old direction until the row was rebuilt.
  - `DisplayOptions::placeholder` draws placeholder text, faded, in an empty block.
- Clipboard: pasted block attributes keep only the ones the block type declares.

The `@canvist/web` bundle budget moves to 354,000 gzipped bytes, for update vetoes, editor settings, `can()` dry runs, and text alignment, which every host runs.

#### Add subscript, superscript, highlight, and TipTap's text style kit

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #155](https://github.com/canvist/canvist/pull/155)

canvist's first extensions beyond TipTap's StarterKit, each behind its own Cargo feature in `canvist_extensions` (`full` enables every one), with TipTap's JSON names, commands, and keys:

- `Subscript` (`Mod-,`) and `Superscript` (`Mod-.`), which exclude each other.
- `Highlight`: `==text==`, `Mod-Shift-h`, and a `color` attribute (multicolour by default; `Highlight { multicolor: false }` matches TipTap's default).
- `TextStyle` with `Color`, `BackgroundColor`, `FontFamily`, `FontSize`, and `LineHeight`, which each add one attribute to the `textStyle` mark, with set and unset commands and a query for the shared value.

Supporting changes:

- `canvist_model`: `SchemaBuilder::block_attrs` and `mark_attrs` add attributes to types other extensions register, like TipTap's global attributes. `MarkSpec::excludes_registered` excludes marks only when the schema has them. `EmbedSpec::attrs` sets an embed's defaults.
- `canvist_core`: `commands::update_mark_attrs` rewrites one mark's attributes run by run, keeping each run's others.
- `canvist_layout`: `TextStyle::baseline_shift` and `TextPatch::baseline_shift` raise or lower text like CSS `vertical-align`, in canvas layout and server-rendered HTML alike. `AttrBinding::LineHeight` reads a mark's line height. The StarterKit theme styles `subscript`, `superscript`, and `textStyle.backgroundColor` and `lineHeight`. `TextStyle` has a new public field, so code that builds one literally must set `baseline_shift`.
- Clipboard formats: HTML reads and writes `<sub>`, `<sup>`, `<mark data-color>`, and `<span style>`; Markdown writes `==text==` and GitHub's `<sub>` and `<sup>` tags and reads them back. Pasted marks keep only the attributes their type declares.
- `canvist_headless`: the `full` feature registers every extension by name in `Engine::named`, which `canvist_headless_wasm` and the Dart bridge enable. The browser editor still compiles the StarterKit only. `Engine::named` now registers names in one fixed order whatever order they are given in, so the same names always build the same schema and every binding nests and serializes marks alike.
- `@canvist/headless/full` and the Dart `canvist` package export a typed descriptor and handle for each new extension, generated from the new full metadata snapshot. `allExtensions` (TypeScript) and `Extensions.starterKit` (Dart) list them; `starterKit` is unchanged.
- Conformance fixtures can list `extensions` to add to the StarterKit, and every runner supports them.

The StarterKit theme's rules for blocks, marks, and embeds beyond the StarterKit sit behind a new `canvist_layout` feature, `theme-extensions`. `canvist_canvas`, `canvist_canvas_wasm`, and `canvist_paint` turn it on. `@canvist/web` builds without it, and its bundle budget moves to 352,000 gzipped bytes for the engine growth every host shares.

#### Record every commit for hosts that lay a document out

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #152](https://github.com/canvist/canvist/pull/152)

With the new `journal` feature, `Doc::record_commits` turns on a journal of every commit that changes the document: local calls, collaborators' updates, the shared undo history, and the repairs collaboration makes. `Doc::take_commits` drains it. A host keeping a layout applies each commit, so changes made outside its own `Doc::edit` calls, such as commands other code runs or updates from peers, still reach the layout.

`Renderer::display_list` returns the display list `Renderer::svg` paints, so native hosts can compare their own rendering with server rendering.

#### Add `canvist_headless`, the document model and editing engine with no UI

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #108](https://github.com/canvist/canvist/pull/108)

Add `canvist_headless`, the canvist document model and editing engine with no UI, for servers, scripts, and tests.

- `Engine` registers extensions once (with typed handles) and is `Send + Sync`; each `Doc` is `Send`. Load and export ProseMirror/TipTap JSON, HTML, Markdown, and plain text, run typed or named commands against explicit selections, answer queries, paste, undo, and take `Snapshot`s.
- `Position` addresses text by block path and UTF-16 offset, the same in every language. `ErrorCode` gives every failure a stable name.
- The `collab` feature makes a `Doc` a Yjs peer and a y-sync server endpoint (`receive_sync` returns the reply and what to relay), and `validate` reports shared content the schema rejects. The `ssr` feature adds a `Renderer` for HTML and SVG through `canvist_layout` and `parley` with a bundled font. The default build has neither.
- `conformance/` holds language-neutral fixtures (input, operation script, expected output) that every binding runs; the Rust runner passes all 30.
- `canvist_core`: `Editor::apply_external` and `EditorState::apply_external` let a collaboration binding change the editor's own document, so a shared document is held once.
- `canvist_collab`: `Binding::rejected_blocks` counts shared items the schema hides, and the `sync` feature makes `Binding` and `SyncSession` `Send + Sync`.

#### Add `canvist`, a pure Dart package, and rebuild `canvist_flutter` on it

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #113](https://github.com/canvist/canvist/pull/113)

Add `canvist`, a pure Dart package (`platforms/dart`, no Flutter) over `canvist_headless`, and rebuild `canvist_flutter` on top of it.

- The Rust adapter (`canvist_dart`, formerly `canvist_flutter`) binds `canvist_headless` through flutter_rust_bridge and is compiled by the Dart build hook, so `dart run`, `dart test`, and `dart build cli` work on macOS and Linux with the Dart SDK alone. A small loader finds the library through the Dart VM's native-assets mapping, which flutter_rust_bridge's file-name loader cannot.
- `EngineBuilder.add(Extensions.bold)` returns typed handles, generated from the extension metadata, whose methods return typed `Command`s and `Query<T>`s. Engines, documents, formats, UTF-16 positions, snapshots, `CanvistException` with shared `ErrorCode`s, and the Yjs peer and y-sync server API mirror the Rust and TypeScript packages.
- `dart test` passes the shared conformance fixtures (30 of 30), API tests, and an end-to-end test of the `dart:io` example server (Markdown conversion plus a y-websocket endpoint) with two peers over WebSockets. A new `dart` workflow runs them on Linux and macOS without Flutter.
- `canvist_flutter` now depends on and re-exports `canvist`; its example app and integration tests use the real engine instead of the placeholder handle.
- `Engine::named` registers StarterKit extensions by name, shared by the TypeScript and Dart bindings.

#### Ship every extension in `@canvist/headless/full`, a second WebAssembly module

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #169](https://github.com/canvist/canvist/pull/169)

`@canvist/headless` compiles in TipTap's StarterKit only, so its module stays at 1,060 KB raw (444 KB gzipped), inside its 1,200 KB budget. Every other extension is in `@canvist/headless/full`, a second module with the same API, as `@canvist/headless/scene` is for canvas scenes:

```ts
import { createEngine, highlight, starterKit } from "@canvist/headless/full";

const engine = await createEngine([...starterKit, highlight]);
```

- `@canvist/headless` exports the core and StarterKit descriptors. Its `createEngine` only accepts StarterKit extensions, so passing another one is a type error. `@canvist/headless/full` also exports every other descriptor, `extras`, and `allExtensions`.
- The emoji table is data rather than code. The full module loads it the first time an engine registers `emoji`, so neither module compiles it in.
- `bench/overhead.ts` checks both modules: 1,200 KB for the StarterKit one and 1,400 KB for the full one, which comes to 1,321 KB (551 KB gzipped).
- `canvist_extensions` adds the `emoji-data` feature, which compiles the gemoji table in, and `extras`, which is `full` without it. Without `emoji-data`, `emoji::load` supplies the table at runtime, and `emoji::is_loaded` says whether one is. `canvist_headless` passes `extras` through. `full` still includes everything, so the Dart package keeps the table compiled in.

#### Load, transform, and export canvas scenes on a server

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #136](https://github.com/canvist/canvist/pull/136)

`canvist_headless`'s new `scene` feature adds `SceneEngine` and `SceneDoc`. They load canvas scenes from JSON (flat or nested) or Yjs state, run canvas commands, edit inspector fields, transform scenes in transactions with undo, and export the page or chosen nodes as SVG or PNG with the renderer the canvas draws with. With `collab`, a scene shares and merges Yjs updates. Scene failures carry the existing stable error codes.

`@canvist/headless/scene` exposes the same in TypeScript, with `SceneJson` types for every node, property, paint, effect, and shape. It is a separate WebAssembly module, so the document entry point's size is unchanged.

#### Render documents on JavaScript servers with `@canvist/headless/ssr`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #154](https://github.com/canvist/canvist/pull/154)

`@canvist/headless/ssr` renders a document as semantic HTML and a stylesheet laid out exactly as `@canvist/web` paints it, so a page shows the text before any JavaScript runs and the live editor hydrates from it without moving a pixel. It works in Node, Deno, Bun, and Workers, and so in Next.js server components and Nuxt server routes.

```ts
import { createRenderer } from "@canvist/headless/ssr";

const renderer = await createRenderer({
	theme: { bodyFamily: "Inter, sans-serif" },
});
const { html, css } = renderer.html({ format: "markdown", input: "# Hello" }, {
	width: 640,
});
```

- `renderer.html(content, { width })` returns `{ html, css }`, `renderer.page(content, { width })` a complete page, and `renderer.svg(content, { width })` an SVG image for previews. Content is text in a format or ProseMirror JSON, the same `Content` type `@canvist/web` takes.
- `createRenderer({ extensions, theme, fonts })` takes the browser editor's extensions and `ThemeOptions`, and font files for SVG text. `registerFont(bytes)` adds one later.
- Rendering is a third WebAssembly module, `wasm-ssr/`, so the document entry point stays small.
- `ThemeOptions` and `Content` are now exported by `@canvist/headless`, and `@canvist/web` re-exports them.
- `canvist_layout` gains a `json` feature with `StarterKitOptions::from_json`, which reads the theme options as both packages pass them. `canvist_headless`'s `ssr` feature enables it and re-exports `canvist_layout`.
- The `ssr_page` Rust example is gone: `examples/web` now renders its server-rendered pages with `@canvist/headless/ssr` on each request, including a React page rendered with `renderToString` and hydrated with `hydrateRoot`.

- **Return the commits a y-sync message applied.** `Doc::receive_sync_changes` handles a y-sync message as `receive_sync` does and also returns the commit of every update that changed the document, so interactive hosts lay out only what changed. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #161](https://github.com/canvist/canvist/pull/161)

#### Add images, YouTube and Twitch videos, audio, and file attachments

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #169](https://github.com/canvist/canvist/pull/169)

Five media blocks, each behind its own Cargo feature (`media` enables them all, and `full` includes them). Each is an atomic block whose attributes say what to show. Layout reserves a slot for it, sized by its `height` attribute, and the host draws the picture, player, or file card there:

- `Image` (`image`): `setImage` with `src`, `alt`, `title`, `width`, and `height`. Typing `![alt](src "title")` inserts one, even with typography's curly quotes.
- `Youtube` (`youtube`) and `Twitch` (`twitch`): `setYoutubeVideo` and `setTwitchVideo`, with TipTap's attributes. As in TipTap, they refuse URLs that are not `http(s)` on YouTube's or Twitch's hosts, so a `javascript:` URL never becomes a frame.
- `Audio` (`audio`): `setAudio` with `controls`, `autoplay`, `loop`, and `muted`.
- `File` (`file`): Remirror's attachment card, with `insertFile`, `url`, `fileName`, `fileType`, and `fileSize`.

All five are data-driven by one implementation. Attributes equal to their default are left out, as everywhere else.

- HTML reads and writes TipTap's markup: `<img>`, `<audio>`, and `<iframe>` inside `<div data-youtube-video>` or `<div data-twitch-video>`, with a `title` so assistive technology can name the frame. File cards use `<div data-type="file">`. An image inside a paragraph splits it, and iframes from other sites are dropped.
- Markdown writes and reads images as `![alt](src "title")`; other media become links, a file without a name linked by its URL.
- The StarterKit theme reserves slots for video, audio, and file blocks.

Media commands type their source as a required string in TypeScript and Dart, as Rust already required; before, `setImage({ src: null })` type-checked and failed at runtime. Server-rendered image slots carry `role="img"` and the image's `alt` text as their accessible name. An empty `alt` marks a decorative image, which gets none.

#### The full editor engine for iOS and Android

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #157](https://github.com/canvist/canvist/pull/157)

`canvist_ffi`, the native binding behind the `Canvist` Swift package and the `canvist-android` Kotlin library, now runs the real editor instead of a placeholder string. An `Editor` owns a document with the StarterKit's commands, lays it out with `canvist_layout`, and hands the platform a display list to paint.

- **Typed commands in Swift and Kotlin.** Generated handles (`kit.bold.toggleBold()`, `kit.heading.toggleHeading(level: 2)`) build commands checked against the same metadata as Rust, TypeScript, and Dart. Queries decode to typed values.
- **Platform text.** `CoreTextMeasurer` and `PaintMeasurer` measure with each platform's own text engine, so lines wrap where UIKit and Android would wrap them.
- **Platform text input.** The document is exposed the way `UITextInput` and `InputConnection` address text, with marked text for IME composition, autocorrect replacements, and the geometry for carets, selection handles, and candidate windows.
- **Accessibility.** Blocks with their roles (headings, list items, quotes, code) and visual lines, for VoiceOver and TalkBack.
- **Collaboration.** Editors are Yjs peers, through updates or the y-sync protocol.

`canvist_headless` gains `Doc::can_undo` and `Doc::can_redo`, which answer from the shared history on a collaborative document.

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

#### Add tables

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #177](https://github.com/canvist/canvist/pull/177)

`Table` (feature `table`, included in `full`) is TipTap's TableKit. It adds a `table` of `tableRow`s holding `tableCell`s and `tableHeader`s, each cell holding blocks, with TipTap's `colspan`, `rowspan`, and `colwidth` attributes.

- **Commands:**
  - `insertTable`;
  - `addColumnBefore`, `addColumnAfter`, `deleteColumn`;
  - `addRowBefore`, `addRowAfter`, `deleteRow`;
  - `deleteTable`, `mergeCells`, `splitCell`, `mergeOrSplit`;
  - `toggleHeaderRow`, `toggleHeaderColumn`, `toggleHeaderCell`;
  - `setCellAttribute`, `goToNextCell`, `goToPreviousCell`, `fixTables`.
- **Query:** `tableCell` returns where the selection head sits, with its spans and the table's size.
- **Selections:** a selection from one cell to another selects the rectangle of cells between them.
- **Keys:** Tab moves to the next cell and adds a row past the last. Backspace and Delete never join text across a cell's edge, and deleting a selection across cells clears them.
- **Headers:** toggling the header row or column leaves the corner cell to the other one when it is on, as TipTap does, so toggling twice changes nothing.
- **Repairs:** short rows are padded with empty cells after every structural change, including a gap left of a cell that spans down from the row above.

`canvist_model` adds `TableMap`, which places a table's cells on its grid from their spans.

Layout places tables on a grid:

- Columns take their `colwidth`, or an even share of what is left.
- Each row is as tall as its tallest cell, and spanning cells grow their last row.
- Grid lines are drawn as CSS's collapsed borders.
- Hit testing, arrow keys, incremental relayout, and splicing all follow the grid.
- A keystroke in a table of 1,000 cells relays out in about 7 µs.

The HTML renderer writes a fixed-layout `<table>` with the same column widths, and gives header cells a `scope`: `col` across the first row and `row` down the first column. The StarterKit theme draws hairlines and tints header cells.

HTML reads and writes `<table>` as TipTap does, including bare text in cells and a row that a merged cell spans entirely. Markdown writes a GitHub pipe table when the table fits one exactly, and HTML when it does not. It reads both back, with column alignment.

Grid layout sits behind a new default `canvist_layout` feature, `tables`, which `canvist_canvas`, `canvist_canvas_wasm`, and `canvist_paint` turn on. `canvist_web` builds without it, and the `@canvist/web` bundle budget moves to 357,000 gzipped bytes and its wasm budget to 343,000, for the grid hooks every host carries.

#### Collaborate over y-websocket out of the box with `@canvist/web/collab`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #165](https://github.com/canvist/canvist/pull/165)

`@canvist/web/collab` joins a browser editor to a room on any server that speaks y-websocket's protocol: y-websocket's own server, canvist's `receiveSync` servers, or canvist Cloud Sync. The editor is the Yjs peer itself, so there is no `Y.Doc` to keep in step, and JavaScript Yjs peers in the room see the same document.

```ts
import { connect, createEditor } from "@canvist/web/collab";

const editor = await createEditor(element);
const connection = connect(editor, {
	url: "wss://sync.example.com",
	room: "notes",
});
await connection.whenSynced();
```

- `createEditor` from `@canvist/web/collab` loads a second WebAssembly module (`wasm-collab/`) with Yjs inside, so editors that don't collaborate never download it. `loadCollab(source)` loads it from elsewhere.
- `connect(editor, { url, room, params, clientId, reconnect, WebSocket })` returns a `Connection` with `status`, `synced`, `clientId`, `subscribe`, `whenSynced`, and `disconnect`. It reconnects with backoff and catches up both ways.
- Undo is per person: `Mod-z`, `editor.undo()`, and the `undo` command revert only this peer's changes, grouped by word as when editing alone.
- `canvist_headless`: `join_message()` and `Engine::join_sync` join a shared document over y-sync with no state of its own; `Doc::receive_sync_changes` also returns the commit of each remote change; `Doc::history_step` undoes or redoes and returns the update; `Doc::shared_history_key` and `Doc::shared_history_command` identify History's keys and commands on a shared document, which `press` and `run_named` now answer with the shared history. `Doc::edit` joins any follow-up the shared state needed to the update it returns, and integrating a collaborator's change no longer advances the document's clock (y-websocket echoes each update to its sender, which split typing into one undo step per key).
- `canvist_core`: `UndoGrouping` is the rule `UndoHistory` groups changes by, on its own, so a shared history can group the same way.

#### Edit on the web: EditContext input, IME, clipboard, drag and drop, accessibility

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #140](https://github.com/canvist/canvist/pull/140)

- Text arrives through `EditContext` in Chromium, with the paragraph and caret bounds the platform's input methods need, and through a hidden textarea everywhere else. `input: "textarea"` forces the textarea, as a kill switch for `EditContext` problems.
- Compositions from input methods and dead keys show as preedit text and commit in place. Key bindings follow the platform (`Mod` is Cmd on Apple devices), detected from the browser or set with `platform`.
- Click, Shift-click, double-click, and triple-click select; dragging extends by the unit the press selected. Copy, cut, and paste carry HTML and plain text; the selection can be dragged to move or copy it, and drops from other applications land where they fall.
- A visually hidden copy of the document, the same semantic HTML the server renders, is refreshed on idle for screen readers and find-in-page.
- Every input event is painted in its own task. `editor.inputLatency()` reports input-to-paint times; the browser tests hold their 95th percentile under 8 ms and type a 1,000-key burst without dropping a key.
- `Engine::with_platform` in `canvist_headless` chooses what `Mod` means in key bindings.

#### Add `@canvist/web`, the canvas editor for the browser, with a fonts plugin

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #137](https://github.com/canvist/canvist/pull/137)

- `@canvist/web` and `canvist_web` paint the document on an opaque Canvas2D context with HiDPI backing stores, dirty-rectangle repaints, and baselines and backgrounds snapped to the browser's own pixel grid. `createEditor` types commands, queries, and plugin APIs from what you register.
- Text is measured by the browser: `measureText` advances with kerning placed as shapers place it, line boxes read from the DOM, family lists resolved to the face the DOM uses, and DOM ranges for Arabic and for Firefox's fractional sizes. The canvas wraps where server-rendered HTML does.
- `@canvist/web/fonts` loads faces from URLs or bytes with `unicode-range` and `font-display`, builds metric-compatible fallbacks, lists local fonts through `queryLocalFonts`, and writes the same faces as `@font-face` CSS for SSR.
- `canvist_layout`: `TextMeasurer` batches carry line-box requests that a measurer may answer; `DocumentLayout::forget_fonts` relays out only the blocks a loaded face affects; `measure_stats`, `line_ranges`, `fonts`, and `font_metrics`; kerning between adjacent segments; `chromium_breaks`; border widths snapped to device pixels; `Theme::starter_kit_with` for dark and custom-font themes, and `Chrome::background`. `to_html` now sets the background and `text-spacing-trim: normal`, the StarterKit code stack no longer names `ui-monospace`, and graphemes come from the editor's segmenter. `ParleyMeasurer` sets a variable font's optical size to the font size, as browsers do.
- `canvist_headless`: `Doc::edit` runs editor calls with a host's clock and line navigator, and `Doc::command_named` resolves a named command.
- `@canvist/headless` exports its generated extension descriptors at `@canvist/headless/extensions`, with no WebAssembly.

### 🐛 Fixed

- **Reject executable link schemes in HTML exports.** Clipboard and headless HTML export omit href for links with unsupported schemes while preserving text and formatting. Both HTML serializers use the same navigation policy and continue escaping allowed attribute values. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #218](https://github.com/canvist/canvist/pull/218)

#### Fit the web editor in its 350 KB budget

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #137](https://github.com/canvist/canvist/pull/137)

- `@canvist/web` now ships 349.8 KB gzipped, measured as an app bundles it (`npm run size`, enforced in CI). The WebAssembly module is optimized without inlining, which gzips smaller.
- `canvist_layout::css_number` formats CSS numbers without `core`'s float formatting, which no longer links into the module.
- `EditorState::change` and `InputRule::new` keep one copy of their logic instead of one per command and rule, and `Engine::metadata` is built on first use.

<details>
<summary><strong>🧪 Testing</strong></summary>

#### React and Vue bindings, and hydrating server-rendered HTML

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #141](https://github.com/canvist/canvist/pull/141)

- `@canvist/react` adds `useCanvistEditor`, `useEditorState` (through `useSyncExternalStore`), and `<CanvistEditor />`. `@canvist/vue` adds the same composables and a component that emits `ready` and `update`. Both are typed from the extensions and plugins you register.
- `editor.subscribe(listener)` in `@canvist/web` calls back after every document or selection change.
- `createEditor` hydrates server-rendered HTML: given an element holding canvist's `.cv-doc` markup, it reads the document from it, keeps it on screen until fonts settle, and swaps in the canvas in one frame, with no layout shift.
- `examples/web` shows a plain page, React, Vue, and a page rendered by the new `ssr_page` example in `canvist_headless`, with Playwright tests in every browser.

</details>
