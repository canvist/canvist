# Changelog

## [0.3.1](https://github.com/canvist/canvist/releases/tag/v0.3.1) (2026-12-14)

Grouped release for `sdk`.

### 🚀 Feature

#### Migrate hosted services and website deployment to LeptosKit Cloud

_Packages:_ 🟠 _rust:canvist_dictation_relay_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #313](https://github.com/canvist/canvist/pull/313)

Port `canvist_cloud`, `canvist_dictation_relay`, and the website off Railway Cloud onto LeptosKit Cloud (`leptoskit.workspace.toml`, per-app `leptoskit.toml` and `monosecret.toml` manifests, root `.leptoskitignore`, and GitHub Actions workflows).

- **`canvist_cloud`**: adopt `leptoskit_axum` (`Readiness`, `GracefulShutdown`, `serve_listener_with`, `shutdown_signal`) for `/healthz` and `/readyz` probes and platform drain delays, add rustls Postgres TLS support (`sslrootcert=` / `PGSSLROOTCERT` alongside webpki and system roots) and `LEPTOSKIT_DB_MAX_CONNECTIONS` pool sizing, scope the room flush loop and Stripe usage reporter to the Sync role, block Kubernetes internal DNS names in webhook SSRF checks, and run the container as numeric UID/GID `10001:10001`.
- **`canvist_dictation_relay`**: adopt `leptoskit_axum` (`Readiness`, `GracefulShutdown`, `serve_listener_with`, `shutdown_signal`) exposing both `/healthz` and `/readyz`, and run the container as numeric UID/GID `10001:10001`.
- **`website`**: add `/healthz` and `/readyz` handlers and upstream `Host` forwarding in `Caddyfile`, switch `astro.config.ts` and `website/Dockerfile` from `RAILWAY_PUBLIC_DOMAIN` to `LEPTOSKIT_PUBLIC_ORIGIN`, and run Caddy as numeric UID/GID `10001:10001` with writable `/tmp` XDG paths.
- **CI, scripts, and docs**: replace Railway deployment and variable management in `publish.yml`, `deploy-staging.yml`, `services/cloud/stripe/setup.ts`, and internal/user docs with `lk cloud deploy`, `lk cloud secret set`, and `lk workspace check`.

### 🐛 Fixed

#### Fix base-36 `BlockId` JSON and eliminate core/extension scale traps and WASM leaks

_Packages:_ ⚪ _rust:canvist_core_, ⚪ _rust:canvist_extensions_, ⚪ _rust:canvist_extension_character_count_, ⚪ _rust:canvist_extension_clear_formatting_, ⚪ _rust:canvist_extension_clipboard_, ⚪ _rust:canvist_extension_details_, ⚪ _rust:canvist_extension_emoji_, ⚪ _rust:canvist_extension_find_and_replace_, ⚪ _rust:canvist_extension_hashtag_, ⚪ _rust:canvist_extension_markdown_reveal_, ⚪ _rust:canvist_headless_wasm_, ⚪ _rust:canvist_layout_, ⚪ _rust:canvist_web_, 🟢 _rust:canvist_model_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #319](https://github.com/canvist/canvist/pull/319)

Fixes a `BlockId` base-10 serialization bug in `Document::to_json_string`, eliminates quadratic and full-document scale bottlenecks across `canvist_core` and extensions, and strips accidental `zmij`, `ipnsort`, `driftsort`, and Unicode debug-table leaks from WebAssembly builds.

##### What changed

- **Base-36 `BlockId` serialization fix:** `Document::to_json_string` now writes `BlockId` in base 36 via a stack-buffered formatter shared with `BlockId::Display`, matching `Document::to_json` and `BlockId::from_str`.
- **Core & regex speedups:** `structure::delete_range` now batches contiguous covered sibling ranges per tree level (O(depth + removed) instead of O(N^2)), `commands::marks_at` uses single-pass `InlineText::marks_around`, `is_mark_active` avoids allocation at collapsed carets, and `mini_regex` tracks required-byte multiplicity and a secondary literal byte so input rules reject non-matching trigger characters before spawning the PikeVM.
- **Extension scale fixes:** `Details::after_update` repairs only touched/inserted details blocks instead of scanning all blocks on every structural edit; `MarkdownReveal` checks boundaries without allocating all-runs vectors; `CharacterCount` adds ASCII fast paths and early-exit limit checks; `ClearFormatting` removes only present mark kinds and skips top-level lifts; `FindAndReplace` hoists pattern compilation, adds exact/ASCII fast paths, and binary-searches navigation steps.
- **WASM size & binding cleanups:** `clipboard::html_write` serializes ink strokes via `canvist_model::write_value_json` (removing `serde_json`/`zmij` from `/full`), `display`/`emoji`/`hashtag` use `canvist_model::sort_compact_by` on `wasm32`, `canvist_web` removes `{other:?}` debug formatting, and `canvist_headless_wasm` streams `snapshot()`, serializes `query_value()` directly, and fast-paths empty/`null` arguments.

<details>
<summary><strong>⚡ Performance</strong></summary>

#### Cut SSR/scene/canvas WASM sizes, add `@canvist/ssr/html`, and speed up FFI/mobile hosts

_Packages:_ ⚪ _@canvist/ssr_, ⚪ _rust:canvist_canvas_, ⚪ _rust:canvist_canvas_wasm_, ⚪ _rust:canvist_desktop_, ⚪ _rust:canvist_ffi_, ⚪ _rust:canvist_headless_, ⚪ _rust:canvist_headless_wasm_, ⚪ _rust:canvist_layout_, ⚪ _rust:canvist_paint_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #325](https://github.com/canvist/canvist/pull/325)

Adds a lightweight `@canvist/ssr/html` entrypoint that omits `parley` and the bundled TTF (~3.4x smaller WASM for HTML-only SSR), deduplicates the bundled Atkinson Hyperlegible font via a single static slice and zero-copy `Blob` registration, trims unused `canvist_layout` extension features from starter-kit canvas/SSR builds, upgrades `canvist_ffi`'s `TextIndex` to an incremental chunked Fenwick tree, adds unchanged-frame and caret-blink fast paths in `canvist_ffi`, strips iOS static libraries in `platforms/apple/build.sh`, and optimizes CoreText and Android measurement and clip culling.

##### What changed

- **Lightweight `@canvist/ssr/html` entrypoint (`canvist_headless`, `canvist_headless_wasm`, `@canvist/ssr`):** Added `ssr-html` feature omitting `parley` and the bundled font (`@canvist/ssr/html` WASM: 451.6 KB raw / 179.2 KB gz vs 1.48 MB raw / 597.1 KB gz full — 70% smaller, 3.3x reduction), exported `@canvist/ssr/html` (`createHtmlRenderer`, `HtmlRenderer`, `loadHtmlRenderer`) with 100% test coverage.
- **Bundled font deduplication & unused feature trimming (`canvist_paint`, `canvist_layout`, `canvist_canvas`, `canvist_canvas_wasm`, `canvist_headless`, `canvist_desktop`):** Added `canvist_paint::bundled_font()` backed by a single `static` byte slice and `ParleyMeasurer::register_static_font` (zero-copy `Blob`, eliminating the duplicate 54 KB TTF copy in `@canvist/scene`), and gated `canvist_layout/{ink,kinetic,tables,theme-extensions}` on `canvist_headless/extras` (`@canvist/ssr wasm`: -15.6 KB gz; `@canvist/scene wasm`: -41.2 KB gz; `@canvist/canvas wasm`: -42.1 KB gz).
- **Incremental `TextIndex` & fast frames (`canvist_ffi`):** Upgraded `TextIndex` to a chunked slab + Fenwick tree (`CHUNK_TARGET = 16`, `CHUNK_MAX = 32`) with incremental `Split`, `Join`, `InsertBlocks`, and `RemoveBlocks` handling, deduplicated collapsed-caret offset lookups in `Session::selection`, and added `PaintedState` fast paths skipping `DisplayList` rebuilds on unchanged frames (4.2 us -> 68.9 ns, 61x) and caret-blink toggles (~1.5 us). Added `enter_and_join` and `caret_blink` benchmarks and registered `canvist_ffi/keystroke` in `tools/bench/speed.json`.
- **Apple & Android hosts (`platforms/apple`, `platforms/android`):** Added `strip -x` for iOS static libraries in `platforms/apple/build.sh`, an `O(N)` `CTRunGetAdvances` fast path in `CoreTextMeasurer.swift`, zero-allocation `isRtl` + reusable scratch buffers in `PaintMeasurer.kt`, and clip-bounds item culling in `DisplayPainter.kt` / `CanvistView.kt`.
- **Tightened budgets (`tools/bench/size.json`):** Added `@canvist/ssr html wasm` / `@canvist/ssr html JS` tracking and tightened stale gzip/raw budgets for `@canvist/ssr`, `@canvist/scene`, `@canvist/canvas`, and `libcanvist_ffi`.

#### Speed up web text measurement, batched Canvas2D painting, scroll blitting, and DOM input

_Packages:_ ⚪ _@canvist/web_, ⚪ _rust:canvist_web_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #324](https://github.com/canvist/canvist/pull/324)

Replaces per-item `web-sys` Canvas2D bridge calls with a compact batched command buffer, drops the `web-sys` dependency from `canvist_web`, adds a pair-kerning fast path and targeted font eviction to `CanvasMeasurer`, caches incremental `AccessibilityMirror` DOM patches, coalesces pointer drag updates and layout reads in `InputBridge`, enables exact device-pixel scroll blitting, and strips duplicated JSDoc comments from generated `wasm-bindgen` JS glue.

##### What changed

- **Batched Canvas2D command buffer & zero `web-sys` (`canvist_web`, `@canvist/web`):** Removed `web-sys` from `canvist_web`, encoded all paint ops into a flat 9-opcode typed stream with RGBA palette deduplication, and executed them in `CanvasPainter` with context state deduplication (`@canvist/web wasm`: 315.3 KB -> 313.3 KB gz, -4.2 KB raw / -2.0 KB gz; `@canvist/web collab wasm`: 385.8 KB -> 383.9 KB gz; `@canvist/web app bundle`: 330.3 KB -> 329.9 KB gz).
- **Exact device-pixel scroll blitting (`canvist_web`, `paint.ts`):** Added `Region::Scroll` + `OP_SCROLL_BLIT` so scroll-only frames copy unchanged pixels in device space and repaint only the newly exposed strip plus descender overhang.
- **Pair-kerning text measurement cache (`measure.ts`, `measure.rs`):** Added per-font ASCII single-char width tables and integer-keyed pair-kerning delta caches with full-segment verification and automatic contextual fallback, targeted `forget(families)` eviction, and ASCII UTF-16 length fast paths.
- **Incremental accessibility mirror (`mirror.ts`, `editor.ts`):** Skipped identical HTML updates and patched only changed top-level `.cv-doc` children using shared prefix/suffix diffing, removing redundant mirror scheduling on edits.
- **Zero-reflow input & pointer coalescing (`input.ts`, `input.rs`, `editor.ts`):** Merged version-gated `editContextState` skipping paragraph string copies when unchanged, returned the caret rect inside `frame()` to avoid an extra WASM round-trip, reused frame bounding boxes in `SyncContext`, positioned the hidden textarea with `translate3d`, and rAF-coalesced `pointermove` drags.
- **WASM JS glue trimming (`tools/wasm/optimize-wasm.ts`):** Stripped duplicated `/** ... */` JSDoc blocks from generated `wasm/*.js` while keeping `.d.ts` docs and `/* @ts-self-types */` pragmas intact (`@canvist/web collab JS`: 12.4 KB -> 8.0 KB gz, -35.3%; `@canvist/headless JS`: 10.0 KB -> 9.3 KB gz, -6.5%).
- **Budgets & tests (`tools/bench/size.json`, `packages/canvist-web/tests/perf.test.ts`):** Tightened gzip budgets for `@canvist/web` and `@canvist/headless` JS/WASM artifacts and added unit tests covering pair-kerning fallback, targeted font eviction, all 9 painter opcodes, scroll blitting, and incremental mirror patching.

#### Shrink Dart native library 72% and decouple Flutter caret blink from layout and semantics

_Packages:_ ⚪ _dart:canvist_, ⚪ _canvist_flutter_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #321](https://github.com/canvist/canvist/pull/321)

- Pass size-optimized Cargo release flags (`opt-level=s`, `lto=fat`, `codegen-units=1`, `panic=abort`, `strip=symbols`, `build-override.strip=none`) from `platforms/dart/hook/build.dart` and disable unused `flutter_rust_bridge` default features in `platforms/dart/rust/Cargo.toml`, cutting `libcanvist_dart.so` from 11.45 MB (3.71 MB gzip) to 3.20 MB (1.54 MB gzip) and locking the regression budget in `tools/bench/size.json`.
- Cache the rendered `DisplayList` inside `canvist_dart` so unchanged frames allocate no `ViewItem`s and changed frames avoid cloning `ViewDisplay`, remove per-font `RegExp` allocation and `String.runes` overhead in Dart, and cache `EditorView.fonts`.
- Decouple Flutter's caret blink (`showCaret`) from layout and semantics invalidation so blinking only repaints instead of triggering `performLayout`, FRB `setCaretOn`, and `document.plain_text()` semantics rebuilds; reuse `Paint` objects in `DisplayPainter`, cache resolved font families in `CanvistFonts`, and avoid per-grapheme substring allocation in `ParagraphMeasurer`.

#### Speed up canvas painting, R-tree culling, scene JSON, layout runs, and desktop frames

_Packages:_ ⚪ _rust:canvist_canvas_, ⚪ _rust:canvist_canvas_wasm_, ⚪ _rust:canvist_desktop_, ⚪ _rust:canvist_headless_, ⚪ _rust:canvist_headless_wasm_, ⚪ _rust:canvist_layout_, ⚪ _rust:canvist_paint_, ⚪ _rust:canvist_scene_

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

_Packages:_ ⚪ _rust:canvist_canvas_, ⚪ _rust:canvist_canvas_wasm_, ⚪ _rust:canvist_desktop_, ⚪ _rust:canvist_dictation_, ⚪ _rust:canvist_extensions_, ⚪ _rust:canvist_ffi_, ⚪ _rust:canvist_headless_, ⚪ _rust:canvist_layout_, ⚪ _rust:canvist_paint_, ⚪ _rust:canvist_scene_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #316](https://github.com/canvist/canvist/pull/316)

Eliminates hot-path allocations and quadratic scans across layout, scene, canvas, paint, desktop, and headless crates, and adds a size-optimized `ffi-release` profile for native libraries.

##### What changed

- **Layout:** `O(N)` `apply_override`, LTR bidi skip, `row_slots` free-list, zero-alloc `DisplayList::damage`, `line_grapheme_metrics`, and flt2dec-free float formatting (-27% display list, -40% arrow keystroke).
- **Scene & canvas:** static empty `Arc`s, single-lookup `set_prop`, `insert_records_direct` (-62% bulk insert, -44% `from_json` chains), `Outline::Rect`, `paint_order`, in-place transform drag, and incremental text layout (-45–52% hit-testing).
- **Paint & desktop:** rect fast paths (-68% SVG export, -56% walk, -38% raster), boxed cached `CpuPainter`, and `O(G)` accessibility tree (-74%).
- **Native FFI & build tooling:** added `[profile.ffi-release]` (`opt-level = "s"`, `panic = "abort"`, `strip = "debuginfo"` + post-bindgen strip), reducing `libcanvist_ffi` by 33.8% gzipped (3.31 MB → 2.05 MB raw), removed duplicate bundled font registration, and updated Apple/Android/bench build scripts.

#### Faster document editing, CRDT sync, and streaming Markdown/HTML/JSON exports

_Packages:_ ⚪ _rust:canvist_collab_, ⚪ _rust:canvist_core_, ⚪ _rust:canvist_crdt_, ⚪ _rust:canvist_extension_clipboard_, ⚪ _rust:canvist_extension_hashtag_, ⚪ _rust:canvist_model_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #315](https://github.com/canvist/canvist/pull/315)

Removes allocations and quadratic work from the core editing, CRDT, collaboration, and clipboard export paths.

##### What changed

- **Streaming exports:** Markdown export is about 78% faster, HTML about 49%, and JSON about 24% by streaming directly instead of building intermediate trees.
- **Core & model:** inline `TouchedBlocks`, `blocks_between` range traversal, cached `after_updaters`, `Vec`-backed savepoints, inline capture slots in `mini_regex`, and ASCII fast paths.
- **CRDT & collab:** `Vec`-backed `Value::Map` and `FastProps`, boxed `Value::Transform`, zero-copy snapshot decoding, raw-byte `merge_deltas` splicing, and `O(N)` reconcile skipping unchanged blocks.

#### Speed up CRDT snapshots, lazy hydration, pending queue, drags, and remote splits

_Packages:_ ⚪ _rust:canvist_collab_, ⚪ _rust:canvist_crdt_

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

#### Faster cloud sync and dictation relay with distroless container images

_Packages:_ ⚪ _rust:canvist_dictation_relay_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #317](https://github.com/canvist/canvist/pull/317)

Removes unnecessary allocations and blocking work from the cloud sync server and dictation relay, and switches both Docker images to distroless bases.

##### What changed

- **Cloud sync:** zero-alloc validate scanner, `Bytes` zero-copy responses, `spawn_blocking` for heavy CRDT work, `RwLock` room state, shared `reqwest` client, lazy converter, typed analytics, and `cc-debian13:nonroot` distroless image.
- **Dictation relay:** shared `webpki-roots` TLS connector, lazy timers, reusable outbox buffer, typed provider wire decoding, and distroless image.
- **Cleanup:** deleted obsolete Yjs load/smoke test scripts and duplicate dev dependencies.

#### Stream JSON parsing, eliminate parser allocations, and optimize cloud sync ticks

_Packages:_ ⚪ _rust:canvist_extension_clipboard_, ⚪ _rust:canvist_headless_, ⚪ _rust:canvist_model_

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

</details>

## [0.3.0](https://github.com/canvist/canvist/releases/tag/v0.3.0) (2026-12-09)

Grouped release for `sdk`.

### 💥 Breaking Change

#### Replace yrs with native canvist_crdt across document sync and Cloud

_Packages:_ 🔴 _rust:canvist_collab_, 🟠 _rust:canvist_crdt_, 🟠 _rust:canvist_desktop_, 🟠 _rust:canvist_headless_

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

#### Native CRDT ergonomics across Rust, WASM, TypeScript, Dart, Flutter, and UniFFI

_Packages:_ 🟠 _@canvist/collab_, 🟠 _@canvist/core_, 🟠 _@canvist/scene_, 🟠 _dart:canvist_, 🟠 _rust:canvist_, 🟠 _rust:canvist_ffi_, 🟠 _canvist_flutter_, 🟠 _rust:canvist_headless_, 🟠 _rust:canvist_headless_wasm_, 🟢 _@canvist/web_, 🟢 _rust:canvist_crdt_, 🟢 _rust:canvist_web_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #284](https://github.com/canvist/canvist/pull/284)

Expose uniform, idiomatic native CRDT APIs across every downstream language binding after migrating off `yrs`:

- **Rust (`canvist`, `canvist_headless`, `canvist_ffi`):** re-export `canvist::crdt` behind the `collab` feature, add `SceneEngine::from_state` matching `Engine::from_state`, and update UniFFI (`canvist_ffi`) Swift/Kotlin bindings and docs for `canvist_crdt` and `canvist-sync` v1.
- **WASM & TypeScript (`@canvist/collab`, `@canvist/scene`, `@canvist/web`, `@canvist/core`):** add `fromState`, `joinMessage`, and `joinSync` on `CollabEngine`, add `fromState` on `SceneEngine` (keeping `fromYjs` as a deprecated alias), fix `@canvist/web`'s `randomClientId()` to guarantee non-zero `PeerId`s, and drop `yjs` / `y-protocols` / `y-websocket` / `lib0` devDependencies and test harnesses.
- **Dart & Flutter (`dart:canvist`, `canvist_flutter`):** add `Engine.fromState`, `Engine.joinMessage()`, and `Engine.joinSync()` matching Rust and TypeScript ergonomics, keeping `fromYjs` as a `@Deprecated` alias.
- **WASM32 cleanup (`canvist_crdt`):** box `RemovedInline::Embed`'s `Value` payload to shrink the enum and eliminate `variant-size-differences` on `wasm32-unknown-unknown`.

- **Migrate canvas scene collaboration (`SceneBinding`) to native `canvist_crdt`.** Reimplement `canvist_collab::SceneBinding` on top of `canvist_crdt::CrdtDoc` with incremental `ChangeSet` tracking, Kleppmann's commutative movable tree, unboxed hot property slots (`Transform`, `Size`, `Opacity`, `Visible`, `Locked`, `Clip`, `Name`, `Radius`), reusable native text-frame mirroring, deterministic byte-identical snapshots, and GC-safe compensating collaborative undo — eliminating `yrs`'s `skip_gc: true` drag memory leak and improving scene collaboration performance by 1.9x to 15.7x across all hot paths. _Packages:_ 🟠 _rust:canvist_collab_, 🟠 _rust:canvist_crdt_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #289](https://github.com/canvist/canvist/pull/289)
- **Introduce `canvist_crdt`, the native CRDT engine for documents and canvas scenes.** Add `crates/canvist_crdt`, a `#![forbid(unsafe_code)]`, purpose-built CRDT core unifying document blocks and canvas scene nodes with Kleppmann's commutative movable tree, integer-prefix base-256 fractional indexing, UTF-8 native B+ tree FugueMax text with lossless `SplitMarker` slices and inline embeds, Peritext rich-text marks (including overlapping marks), unboxed scene property values, GC-safe compensating collaborative undo, deterministic columnar snapshots with on-demand lazy hydration, decode limits, and a scalable `canvist-sync` v1 wire protocol and dirty-delta awareness. _Packages:_ 🟠 _rust:canvist_crdt_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #281](https://github.com/canvist/canvist/pull/281)

### 📝 Changed

#### Paint the StarterKit dark theme on canvist's violet Ink

_Packages:_ 🟠 _rust:canvist_layout_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #308](https://github.com/canvist/canvist/pull/308)

The StarterKit dark palette's neutrals move from warm greys to canvist's brand Ink family, so a dark editor sits on the same violet near-black as the rest of canvist. Only the neutrals change. Accent, callouts, highlights, selection and comment tints stay the same.

| Colour        | Before                 | After                  |
| ------------- | ---------------------- | ---------------------- |
| Page          | `#1A1817`              | `#17141F` (brand Ink)  |
| Text          | `#E9E6E3`              | `#EBE8F5`              |
| Rule          | `#3D3936`              | `#3A3450`              |
| Quote bar     | `#57524E`              | `#554F6E`              |
| Code block    | `#0D0C0B` on `#E9E6E3` | `#0D0B13` on `#EBE8F5` |
| Table header  | `#24211F`              | `#221E2E`              |
| Drawing paper | `#211F1D`              | `#201C2B`              |

Each colour keeps the same luminance step as before. Text contrast on the page rises from 14.2:1 to 15.0:1, and on code blocks from 15.7:1 to 16.2:1.

### 🐛 Fixed

#### Replace vello_cpu Canvas2D fallback in `@canvist/canvas` with direct Canvas2D painting

_Packages:_ 🟢 _@canvist/canvas_, 🟢 _@canvist/scene_, 🟢 _rust:canvist_canvas_, 🟢 _rust:canvist_canvas_wasm_, 🟢 _rust:canvist_scene_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #292](https://github.com/canvist/canvist/pull/292)

- Implemented `Canvas2dPainter` directly on `web_sys::CanvasRenderingContext2d` for the non-WebGPU fallback in `canvist_canvas_wasm`, removing the `canvist_paint/cpu` (`vello_cpu` + `fearless_simd` + `vello_common` + `glifo`) dependency from `@canvist/canvas` while keeping the `webgpu` backend and `"cpu"` fallback API contract intact.
- Switched `@canvist/canvas` (`package.json`, `deno.json`, and `tools/bench/size.json`) to `--profile wasm-web --no-opt` and `tools/wasm/optimize-wasm.ts` (`binaryen@132`).
- Added target-specialized `canvist_scene::sort` (delegating to `std` on native and a compact comparator-erased heapsort on `wasm32`) and switched `canvist_scene` and `canvist_canvas` sort sites to eliminate `driftsort`/`quicksort` monomorphizations in both `@canvist/canvas` and `@canvist/scene`.

#### Unify gzip-optimal WASM build pipeline and gate unused module exports

_Packages:_ 🟢 _@canvist/collab_, 🟢 _@canvist/headless_, 🟢 _@canvist/scene_, 🟢 _@canvist/ssr_, 🟢 _@canvist/web_, 🟢 _rust:canvist_headless_wasm_, 🟢 _rust:canvist_layout_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #291](https://github.com/canvist/canvist/pull/291)

- Added shared `tools/wasm/optimize-wasm.ts` running `binaryen@132` `wasm-opt -O3` with inlining disabled (`--*-inline-max-function-size=0`, `--low-memory-unused`, `--zero-filled-memory`, `--converge` on `<2.5 MiB` modules, `--enable-simd` when requested), replacing the package-local script in `@canvist/web`.
- Switched `@canvist/headless`, `@canvist/collab`, `@canvist/ssr`, and `@canvist/scene` to `--profile wasm-web --no-opt` with `RUSTFLAGS="--cfg canvist_omit_docs"` (plus `-C target-feature=+simd128` for `@canvist/scene` so `vello_cpu`/`fearless_simd` emits hardware SIMD128 instead of a 1.2 MiB scalar fallback).
- Gated `WasmEngine` and `WasmDoc` in `canvist_headless_wasm` behind the default `document` feature so `@canvist/ssr` (`--no-default-features --features ssr`) and `@canvist/scene` (`--no-default-features --features scene`) only link the classes they export.
- Replaced `BTreeSet<u32>` in `canvist_layout`'s `visible_spans` with a sorted `Vec<u32>`, eliminating a `BTreeSet<u32>` monomorphization across all layout WASM modules.

#### Shrink CRDT and collaboration WASM footprint without sacrificing native speed

_Packages:_ 🟢 _@canvist/collab_, 🟢 _@canvist/web_, 🟢 _rust:canvist_collab_, 🟢 _rust:canvist_crdt_, 🟢 _rust:canvist_headless_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #290](https://github.com/canvist/canvist/pull/290)

- Added target-specialized `canvist_crdt::sort` (delegating to `std` on native and a type-erased in-place heapsort on `wasm32`) and compact `wasm32` backends for `TextStream::op_index` and `MovableTree::children` while preserving full `BTreeMap`/`BTreeSet` asymptotics on native targets.
- Replaced `TreeNode::named_props`, `LazySnapshot::stream_ranges`, `BlockMap` split-tail maps, snapshot active-peer sets, and `BTreeMap::from_iter` calls with sorted vectors and direct inserts, boxed `RunKind::Embed` attributes, and replaced `to_lowercase()` in ASCII history key matching with `eq_ignore_ascii_case`.
- Reduced `canvist_headless_wasm` (`collab`) by 62.0 KiB raw (-20.6 KiB gzip) and `canvist_web` (`collab`) by 58.2 KiB raw (-18.0 KiB gzip) on stable Rust with zero public API changes.

- **Update locked dependencies with published advisories.** `@canvist/lynx` now locks `serialize-javascript` 7.1.4 (moving past 7.1.2, covered by GHSA-m5mm-p8h7-m29v) and `@canvist/react-native` now locks `cross-spawn` 7.1.2 (moving past 7.0.6, covered by CVE-2026-137199). _Packages:_ 🟢 _@canvist/lynx_, 🟢 _@canvist/react-native_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #304](https://github.com/canvist/canvist/pull/304)
- **Patch Vite past the dev-server module injection advisory.** Vite 8.3.4 is inside the affected range for GHSA-p4f5-76q4-ffq7 (CVE-2026-140097). `@canvist/web` and the web example now resolve Vite 8.4.0. The website lock resolves Vite 8.4.0, with Rolldown 1.3.4, through an npm override of `^8.3.7`. _Packages:_ 🟢 _@canvist/web_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #278](https://github.com/canvist/canvist/pull/278)

#### Bound what untrusted scene input can ask for

_Packages:_ 🟢 _rust:canvist_canvas_, 🟢 _rust:canvist_collab_, 🟢 _rust:canvist_scene_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #301](https://github.com/canvist/canvist/pull/301)

- Added `canvist_scene::MAX_SCENE_DEPTH` (128 levels). Scene JSON, `InsertNodes` steps, and moves now refuse a parent chain deeper than it, so a malformed or hostile scene file can no longer walk the index build and paint recursion off the call stack. Collaborative updates go through the same step validation.
- Added `canvist_scene::MAX_POLYGON_POINTS` (4096). A polygon shape with more points than that is refused by the existing out-of-range property validation, wherever it comes from, and `canvist_canvas`'s polygon geometry clamps the corner count and saturates a star's doubled corner count, so a caller that bypasses validation cannot overflow the count or grow one path past the limit.

- **Drop a `CrdtDoc`'s pending queue on demand.** `CrdtDoc::discard_pending()` discards every operation still waiting in the causal pending queue without integrating it and returns how many were dropped. Document content, version vector, and undo history are untouched, and clients resend what was dropped on their next sync exchange. _Packages:_ 🟢 _rust:canvist_crdt_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #294](https://github.com/canvist/canvist/pull/294)
- **Make snapshot and property intake independent of key order.** Snapshot decoding for the stream directory, node named properties, and node fast properties now collects entries first, sorts once by key with original position as tie-breaker, and keeps the last entry for each repeated key instead of inserting into a sorted vector one entry at a time or trusting wire order. `TreeNode::named_props` and `TreeNode::fast_props` now use one `SortedProps` collection on every target: loads build it from the decoder's already-sorted vector with no allocation of its own, lookups stay logarithmic, and inserting fresh keys moves a bounded number of entries whatever order they arrive in. _Packages:_ 🟢 _rust:canvist_crdt_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #295](https://github.com/canvist/canvist/pull/295)

#### Harden `canvist_crdt` and `canvist_cloud` for multi-agent swarms and high fanout

_Packages:_ 🟢 _rust:canvist_crdt_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #285](https://github.com/canvist/canvist/pull/285)

- Prune unreferenced ephemeral peer IDs from `PeerTable` and `DenseVersionVector` during `CrdtDoc::compact_epoch()` (re-anchoring purged origins cleanly) and add allocation-free `canvist_crdt::protocol::encoded_presence_size()`.
- Replace `O(N)` scans in `canvist_cloud`'s `AwarenessTable` (`owned_by` / `remove_peer`) with an `O(1)` `by_owner` index and bound greeting awareness snapshots (`2,048` entries / `256 KiB`).
- Raise `Room` `FANOUT_CAPACITY` and `MAX_RETAINED_UPDATES` to `1,024`, share lazy-invalidated `Arc<[u8]>` greeting/snapshot frames zero-copy across concurrent joiners, release the room lock before presence fanout, add `Room::apply_batch` for coalesced multi-agent bursts, and run `compact_gc()` / `compact_epoch()` during compaction.

- **Enforce a remote clock ceiling in `canvist_crdt`.** Refuse remote delta operations and snapshots whose logical clock or clock span reaches or exceeds `REMOTE_CLOCK_CEILING` before mutating document state, and widen `Run::contains_op` range checks to `u64` so runs at the top of the clock range cannot become invisible to `find_op`. _Packages:_ 🟢 _rust:canvist_crdt_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #297](https://github.com/canvist/canvist/pull/297)
- **Keep tokenizing HTML proportional to the document's length.** Tokenizing HTML could slow down far faster than the document grew: the search for a raw-text element's closing tag made a lower-cased copy of everything after the element, and the search for the semicolon of a character reference ran over the whole remaining text before applying its length bound. Both searches now stay within the bounds the parser already allows, so tokenizing takes time and allocations proportional to the document's length, and the tokens it produces are unchanged. _Packages:_ 🟢 _rust:canvist_extension_clipboard_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #305](https://github.com/canvist/canvist/pull/305)

#### Keep Markdown inline parsing linear on unclosed delimiters and bare URLs

_Packages:_ 🟢 _rust:canvist_extension_clipboard_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #293](https://github.com/canvist/canvist/pull/293)

The Markdown reader searched for a construct's closer from every delimiter position, so one paragraph of unclosed delimiters — an unclosed `[`, `_a`, `<sub>`, or a run of backticks — cost time quadratic in the paragraph's length. Pasting such a paragraph kept the reader busy far out of proportion to its size, and the same reader serves the Cloud conversion endpoint.

Each inline scan now remembers what it has already examined, so a region of the paragraph is read once per kind of question and parsing a paragraph costs time proportional to its length, whatever delimiters it holds. Bare URLs take part in the same guarantee: the reader asks the writer's scan of each whitespace-free stretch, so a paragraph of URL starts that yields no URL costs one pass over it as well. What the reader recognises and what it produces is unchanged; the reader's tests now also carry a deterministic work counter that holds the scan work to a small constant factor of the paragraph.

- **Keep writing Markdown proportional to the paragraph's length.** Writing a paragraph to Markdown could slow down far faster than the paragraph grew: the search for where a bare URL ends ran again from every scheme start in the paragraph, and every trailing character dropped recounted the whole URL. The writer now searches each stretch once and counts the parentheses once, so writing takes time proportional to the paragraph's length, and what it recognises as a URL and writes is unchanged. _Packages:_ 🟢 _rust:canvist_extension_clipboard_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #298](https://github.com/canvist/canvist/pull/298)

#### Bound the raster sizes untrusted scene input can cause

_Packages:_ 🟢 _rust:canvist_headless_, 🟢 _rust:canvist_paint_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #299](https://github.com/canvist/canvist/pull/299)

- `CpuPainter::new` and `CpuPainter::reset` now refuse a raster of more than `MAX_RASTER_PIXELS` (33,554,432 pixels, 128 MiB as RGBA8) or a side beyond what `vello_cpu` renders (65,408 wide, 65,532 tall), returning `CpuError::TooLarge` instead of allocating an unbounded pixmap or panicking inside the rasteriser; `SceneDoc::export_png` surfaces the refusal as a `render` error.
- `SceneDoc::add_image` now counts an image's bytes with checked arithmetic and refuses a zero side, a side beyond the rasteriser's 16-bit image format, or a byte count beyond the raster budget's memory as `invalidArgs`; `Assets::insert_rgba8` keeps its documented panic with a checked length check, so a wrapping byte count can never store an image.

- **Bound the grid a table's spans can make.** `TableMap::new` sized a table's dense grid from its row and column spans alone, so spans read from imported content could ask for a grid far larger than the table holding them. The grid now shares a fixed budget of slots, the new public `MAX_TABLE_SLOTS`, over the table's rows, and no row grows past its share: a cell crossing the row's last column is cut short there, the way a cell already is by one spanning down into its slot from above, and a cell past it leaves the grid. Tables whose grid fits the budget are built exactly as before, and a table with more rows than the budget still builds a grid one column wide. _Packages:_ 🟢 _rust:canvist_layout_, 🟢 _rust:canvist_model_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #300](https://github.com/canvist/canvist/pull/300)
- **Stop scaling parsed numbers once their result is known.** `parse_finite_f64` scaled its mantissa one 22-digit chunk at a time for the full exponent the text declared, so a declared exponent far beyond what an `f64` can express kept the loop running long after the result could no longer change. The scaling loop now stops as soon as the value becomes infinite (positive exponent) or zero (negative exponent), which it reaches within a small constant number of chunks, so the work of a parse is bounded by its text rather than its exponent. Parsed results are unchanged bit for bit, verified against fixtures captured from the previous behaviour, including signed zeros and values outside the finite range. _Packages:_ 🟢 _rust:canvist_model_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #303](https://github.com/canvist/canvist/pull/303)
- **End a video URL's authority where a browser ends it.** `video_kind` now terminates the authority at `\` as well as `/`, `?`, and `#`, matching how browsers parse `http`, `https`, and protocol-relative URLs. It also removes ASCII tabs and newlines from the input first, as the URL standard does, then refuses whitespace or control characters in the URL's authority only (a browser percent-encodes them in the path, the query, and the fragment), as well as hosts containing characters outside ASCII letters, digits, dots, and hyphens. _Packages:_ 🟢 _rust:canvist_model_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #302](https://github.com/canvist/canvist/pull/302)

<details>
<summary><strong>⚡ Performance</strong></summary>

#### Reduce latency, WASM bundle sizes, and bytes transferred across the workspace

_Packages:_ ⚪ _@canvist/canvas_, ⚪ _@canvist/core_, ⚪ _@canvist/web_, ⚪ _rust:canvist_canvas_, ⚪ _rust:canvist_canvas_wasm_, ⚪ _rust:canvist_collab_, ⚪ _rust:canvist_core_, ⚪ _rust:canvist_desktop_, ⚪ _rust:canvist_dictation_relay_, ⚪ _rust:canvist_extension_clipboard_, ⚪ _rust:canvist_extension_ink_, ⚪ _rust:canvist_extension_list_, ⚪ _rust:canvist_extension_markdown_reveal_, ⚪ _rust:canvist_ffi_, ⚪ _rust:canvist_headless_, ⚪ _rust:canvist_headless_wasm_, ⚪ _rust:canvist_layout_, ⚪ _rust:canvist_model_, ⚪ _rust:canvist_paint_, ⚪ _rust:canvist_scene_, ⚪ _rust:canvist_web_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #279](https://github.com/canvist/canvist/pull/279)

- **Core, layout, collab, FFI, and scene latency:** eliminated per-keystroke allocations and full-document rescans across `canvist_model`, `canvist_core`, `canvist_layout`, `canvist_collab`, `canvist_ffi`, `canvist_headless`, `canvist_paint`, `canvist_canvas`, `canvist_scene`, and `canvist_desktop` (Fenwick-tree `TextIndex`, incremental wrap and scroll caches, pre-indexed keymaps, fast JSON/HTML/Markdown codecs, and compact PikeVM regex matching).
- **WASM bundle minimization:** replaced `core::fmt` float formatting/parsing tables, drift-sort monomorphizations, `serde_json/std`, and small hash maps across WASM crates with table-free helpers and compact arrays, switched `@canvist/canvas` to `--profile wasm-release` with `--cfg canvist_omit_docs`, and reduced `@canvist/web` WASM from 910 KB raw (356.8 KB gz / 282.7 KB br) to 783.8 KB raw (312.2 KB gz / 246.5 KB br) and the Vite app bundle from 371.0 KB gz to 326.8 KB gz.
- **Website and services:** pinned the Bricolage display font axis (`-23.7 KB` per page), removed the `/playground` boot waterfall (`-47.4%` editor-ready latency), and cut allocation and serialization overhead in `canvist_cloud` and `canvist_dictation_relay`.
- **PR regression gates:** re-enabled `bench / speed` and `bench / bundle size` on pull requests and tightened the WASM bundle budgets in `tools/bench/size.json` and `packages/canvist-web/package.json`.

</details>

## [0.2.2](https://github.com/canvist/canvist/releases/tag/v0.2.2) (2026-11-25)

Grouped release for `sdk`.

### 🚀 Feature

#### `@canvist/headless` splits into packages you pick from

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #253](https://github.com/canvist/canvist/pull/253)

`@canvist/headless` carried every feature: the StarterKit and full modules with Yjs compiled in, server-side rendering, and canvas scenes, about 10 MB of WebAssembly in one install. Each now has its own package, and the typed half moves to one with no WebAssembly at all:

| Package             | What it has                                                                       |
| ------------------- | --------------------------------------------------------------------------------- |
| `@canvist/core`     | `Engine`, `Doc`, errors, types, and every extension's descriptor. No WebAssembly. |
| `@canvist/headless` | The StarterKit module, and `/full` with every extension. No Yjs.                  |
| `@canvist/collab`   | The same API with Yjs: `fromYjs`, `share`, `applyUpdate`, y-sync, and `/full`.    |
| `@canvist/ssr`      | Server-side rendering, formerly `@canvist/headless/ssr`, now without Yjs.         |
| `@canvist/scene`    | Canvas scenes, formerly `@canvist/headless/scene`.                                |

Without Yjs, the StarterKit module is 634 KB instead of 1,119 KB (267 KB gzipped instead of 457 KB), the full module 964 KB instead of 1,429 KB, and the renderer 1,826 KB instead of 2,306 KB. The collaborating modules are the size the old ones were.

Every `@canvist/extension-*` package, `@canvist/web`, `@canvist/canvas`, `@canvist/react-native`, and `@canvist/lynx` now depend on `@canvist/core` instead of `@canvist/headless`, so picking an extension or an editor installs no engine module.

##### Migrating

- Documents that collaborate: import `createEngine` from `@canvist/collab` (or `@canvist/collab/full`) instead of `@canvist/headless`. Its engines are `CollabEngine`s and their documents `CollabDoc`s, with the same methods the old ones had. `SyncReply` and `Validation` come from there too.
- `@canvist/headless/ssr` is `@canvist/ssr`, and `@canvist/headless/scene` is `@canvist/scene`, with the same exports. Scene JSON types are also in `@canvist/core/scene`.
- `@canvist/headless/extensions`, `/extras`, and `/native` still work; new code can import them from `@canvist/core`.

#### One crate per extension, combined by canvist_extensions

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #252](https://github.com/canvist/canvist/pull/252)

Each Rust extension is now its own crate under `crates/extensions`, named `canvist_extension_<name>`: `canvist_extension_bold`, `canvist_extension_heading`, `canvist_extension_table`, and so on. An app can depend on exactly the extensions it registers.

`canvist_extensions` keeps every feature and every public path: each feature now enables the matching crate and re-exports its types, so `canvist_extensions::Heading` and `canvist_extension_heading::Heading` are the same type. Nothing changes for code that uses `canvist_extensions` or `canvist::extensions`.

The crates follow TipTap's packages: one per mark and per media type, `canvist_extension_list` for every list type (as `@tiptap/extension-list`), and `canvist_extension_text_style` for the `textStyle` mark and its attributes (as `@tiptap/extension-text-style`).

The helpers the extensions shared are now public, for anyone writing their own:

- `canvist_core::query`: `around`, `attr_around`, `mark_active`, and `shared_mark_attr` read the selection's surroundings by type name.
- `canvist_core::SimpleMark` and `MarkHandle` describe a mark that only switches on and off, such as bold.
- `canvist_model::video_kind` is the policy for which URLs a video block may embed.
- `canvist_extension_media::MediaBlock` describes an atomic block a command inserts, such as an image.
- `canvist_extension_suggestion` finds trigger-character suggestions such as `@ad`, as TipTap's `@tiptap/suggestion` does.

Each extension also has an npm package, `@canvist/extension-<name>`, that re-exports its descriptor from `@canvist/core`, so you can import an extension on its own: `import { table } from "@canvist/extension-table"`. These packages load no WebAssembly.

Dart keeps every extension in one package, `canvist_extensions`, which re-exports the typed descriptors and handles from `canvist`. The engine and existing `Extensions.bold` API remain in `canvist`; no per-extension pub.dev rollout is needed.

- **Markdown reveal: edit the Markdown of the formatting at the caret.** The new `markdownReveal` extension (in the full module) shows the Markdown of the formatting at the caret, as Typora and Obsidian do: `**` around bold text, a heading's `##`, a link's `[` and `](address)`, drawn faint and gone when the caret leaves. The arrow keys stop on both sides of the syntax, typing follows the side the caret is on, and Backspace or Delete over it deletes one of its characters: `**` becomes `*` (bold turns italic), and a heading's `##` becomes `#`. _Packages:_ 🟠 _@canvist/core_, 🟠 _@canvist/headless_, 🟠 _@canvist/web_, 🟠 _dart:canvist_, 🟠 _dart:canvist_extensions_, 🟠 _rust:canvist_extensions_, 🟠 _rust:canvist_extension_markdown_reveal_, 🟠 _rust:canvist_headless_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #250](https://github.com/canvist/canvist/pull/250)

#### Adornments: text an extension shows without it being part of the document

_Packages:_ 🟠 _rust:canvist_core_, 🟠 _rust:canvist_layout_, 🟠 _rust:canvist_web_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #250](https://github.com/canvist/canvist/pull/250)

`Extension::adornments` returns text to show at points in the document, and `Editor::adornments` collects it after every update. `DocumentLayout::set_adornments` lays it out: each adornment sits between the two carets at its point (upstream before it, downstream after it), is drawn faint in its block's style, and never changes document offsets, so hit testing, line edges, and vertical motion stay in document terms. The browser editor passes them to layout after every change.

`Editor::select_with_affinity` sets the selection with the caret on one side of its point, and the browser editor uses it for clicks, so a click keeps the end of a wrapped line, or the side of an adornment, it landed on. A change that alters neither the document nor the selection, such as storing marks for the next character, now keeps the caret's affinity instead of resetting it.

### 📝 Changed

#### Write the table spans the grid was built with to HTML

_Packages:_ 🟢 _@canvist/ssr_, 🟢 _rust:canvist_layout_, 🟢 _rust:canvist_extension_clipboard_, 🟢 _rust:canvist_extension_table_, 🟠 _rust:canvist_model_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #267](https://github.com/canvist/canvist/pull/267)

Server-rendered HTML wrote a cell's `colspan` and `rowspan` as the document held them, while the table's grid clamped them. A cell whose JSON claimed a `colspan` of `4294967295` was laid out across 1,000 columns but exported with the full number. The HTML now carries the clamped spans: at most 1,000 columns and 65,534 rows, the limits browsers apply.

`canvist_model` exports those limits as `MAX_COLSPAN` and `MAX_ROWSPAN`, and the table extension and the HTML reader use them in place of their own copies.

### 🐛 Fixed

- **Load the WebAssembly module again after a failed load.** `mountCanvas` kept the promise of its first module load even when that load failed, so one dropped download made every later `mountCanvas` reject until the page reloaded. A failed load is now forgotten, and the next mount fetches the module again. _Packages:_ 🟢 _@canvist/canvas_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #269](https://github.com/canvist/canvist/pull/269)
- **A WebAssembly module that failed to load can load again.** Each package loaded its module once and kept the first promise, failure included. After a dropped connection, or a first call without the module a Worker has to pass, every later `createEngine`, `createEditor`, `createRenderer`, and `createSceneEngine` failed the same way until the page or process restarted. A failed load is now forgotten, so the next call tries again with its own source. `@canvist/core` has the shared `loadOnce` the packages use. _Packages:_ 🟢 _@canvist/collab_, 🟢 _@canvist/core_, 🟢 _@canvist/headless_, 🟢 _@canvist/scene_, 🟢 _@canvist/ssr_, 🟢 _@canvist/web_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #263](https://github.com/canvist/canvist/pull/263)

#### Fix bugs found reviewing every extension

_Packages:_ 🟢 _@canvist/headless_, 🟢 _@canvist/web_, 🟢 _dart:canvist_, 🟢 _rust:canvist_extensions_, 🟢 _rust:canvist_headless_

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

- **Bound table spans read from JSON.** A cell's `colspan` and `rowspan` from JSON, which a stored document or a collaborator supplies, sized the table's grid as given. The first structural edit in a table with `"colspan": 4294967296`, such as pressing Enter in a cell, built a grid of billions of slots and padded every other row to that width, and never finished. The table commands, the `tableCell` query, and the table repair after each edit now count spans up to the limits browsers apply, 1,000 columns and 65,534 rows, as pasted HTML already did. _Packages:_ 🟢 _@canvist/headless_, 🟢 _rust:canvist_extension_table_, 🟢 _rust:canvist_headless_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #264](https://github.com/canvist/canvist/pull/264)
- **Keep video settings through HTML.** HTML wrote only a video's source and size, so exporting and reading back a document, or copying and pasting a video, lost a YouTube video's `start` and a Twitch video's `autoplay` and `muted`. The frame now carries `start="30"` as TipTap writes it, and `autoplay` and `muted` as boolean attributes, as `<audio>` does, and the reader takes them back. A video that starts from the beginning writes no `start`. _Packages:_ 🟢 _@canvist/headless_, 🟢 _rust:canvist_extension_clipboard_, 🟢 _rust:canvist_headless_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #264](https://github.com/canvist/canvist/pull/264)

#### Destroying an editor stops the work it started

_Packages:_ 🟢 _@canvist/web_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #263](https://github.com/canvist/canvist/pull/263)

- An editor destroyed while fonts were loading, a plugin was setting up, or server-rendered HTML was waiting to hydrate no longer calls into its released WebAssembly afterwards: `ready()` resolves instead of throwing `null pointer passed to rust`, and fonts that finish loading later raise no unhandled rejections. A component that unmounts, or a page that navigates away, in the editor's first moments destroys it in this state.
- Faces the `fonts()` plugin finishes loading after `destroy()` no longer stay in `document.fonts`.
- A second `destroy()` does nothing instead of throwing.
- `createEditor` with content that fails to load, such as JSON with a block no registered extension defines, rejects without leaving its canvas in the element or a listener on `document.fonts`.

- **Measure a replaced document in its own fonts.** Replacing the document, with `setContent` or when a shared document arrives, starts a new layout that numbers its fonts from zero, but the browser kept the previous document's list. When the new document met its fonts in a different order, text was measured and painted in another block's font, such as body text in the heading's bold. The editor now sends the fonts again after replacing the document. _Packages:_ 🟢 _@canvist/web_, 🟢 _rust:canvist_web_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #268](https://github.com/canvist/canvist/pull/268)
- **Keep a view's fonts in step when its first width starts layout over.** A view laid out before it had a width starts layout over at its first real width, and the new layout numbers its fonts from zero. The host now learns them again, so text no longer measures and paints in another block's font, such as body text in the heading's bold, after a frame at zero width. _Packages:_ 🟢 _dart:canvist_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #261](https://github.com/canvist/canvist/pull/261)

#### Escape only what would read as Markdown syntax

_Packages:_ 🟢 _rust:canvist_extension_clipboard_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #249](https://github.com/canvist/canvist/pull/249)

Markdown export no longer backslashes every `_`, `*`, `~`, `` ` ``, `[`, `]` and `\` in text. Each is escaped only where it would otherwise read as syntax, judged with the whole line in view: `snake_case`, `a * b`, `[a note]`, `C:\Users` and the `_` and `~` in a bare URL stay as written, while `*stars*`, `[label](href)` and paired backticks are still escaped. Escaped underscores inside bare URLs used to break those links in GitHub-flavoured renderers.

The Markdown reader now treats bare URLs as text, as GitHub does, so a `_` inside one never starts emphasis, and keeps the hard break that two trailing spaces make at the end of a paragraph line.

- **Reading text over a reversed range no longer crashes the app.** `Editor.textIn` returns an empty string for a range that ends before it starts, instead of panicking, which Swift turned into a crash and Kotlin into an `InternalException`. Android's input connection also reads text around the caret in 64-bit offsets, so an input method asking for `Int.MAX_VALUE` characters after the caret gets the rest of the text rather than a wrapped, reversed range. _Packages:_ 🟢 _rust:canvist_ffi_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #261](https://github.com/canvist/canvist/pull/261)
- **Lay out blocks with absurdly large heights.** Layout sums block heights in 1/64 px integers. A height from a document attribute, such as an image's `height`, can be any finite number, and one of `1e30` converted to `i64::MAX` units, so adding the next block's offset overflowed: a panic in debug builds and negative positions in release. Positions and heights now convert to at most 2^31 px, which keeps every sum in range, as browsers saturate their layout units. _Packages:_ 🟢 _rust:canvist_layout_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #262](https://github.com/canvist/canvist/pull/262)
- **Number ordered lists that start near the ends of the integer range.** An ordered list's `start` attribute can hold any 64-bit integer. Layout added each item's index to it and the HTML renderer subtracted one from it, so a list starting at `9223372036854775807` panicked in debug builds, and in release numbered its second item `-9223372036854775808.`. Both now stop at the ends of the range. _Packages:_ 🟢 _rust:canvist_layout_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #262](https://github.com/canvist/canvist/pull/262)
- **Clamp table colspans to 1,000 columns.** `TableMap` sized a table's grid by every cell's `colspan`, however large. A document whose cell claimed a colspan of `9223372036854775807`, as any JSON can, made layout panic with a capacity overflow, and one of a billion columns tried to allocate gigabytes. A colspan over 1,000 is now clamped to 1,000, as browsers clamp the HTML attribute, so table layout and the table commands see the same grid a browser would. _Packages:_ 🟢 _rust:canvist_layout_, 🟢 _rust:canvist_model_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #262](https://github.com/canvist/canvist/pull/262)
- **Avoid redundant allocations when importing scene JSON.** Scene imports reserve their flattened node list up front and share diagnostic prefixes and format node paths only when an error occurs. Large flat parent chains and cycles keep the same validation and deterministic cycle errors while allocating fewer strings and growing fewer vectors. _Packages:_ 🟢 _rust:canvist_scene_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #257](https://github.com/canvist/canvist/pull/257)
- **Pass scene JSON paths by reference while flattening.** `flatten` takes `&Arc<str>` for the path prefix instead of cloning the `Arc` into the parameter, so clippy's `needless_pass_by_value` lint no longer fails the browser and desktop builds. _Packages:_ 🟢 _rust:canvist_scene_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #260](https://github.com/canvist/canvist/pull/260)

<details>
<summary><strong>⚡ Performance</strong></summary>

#### Lay out long words without rescanning them for every grapheme

_Packages:_ ⚪ _rust:canvist_layout_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #262](https://github.com/canvist/canvist/pull/262)

A word with no break opportunity, such as a long URL or a pasted token, wraps by being cut between graphemes. Each cut found every grapheme boundary from the cut to the end of the word and measured every grapheme by summing advances from the start of the word, so a 40,000-character word took most of a second to lay out. Cuts now measure only the graphemes they take, and a span inside a word counts the characters before it instead of decoding them.

Relaying out a paragraph that is one 2,000-character word after a keystroke takes 0.12 ms instead of 3.1 ms, one 10,000-character word 1.1 ms instead of 57 ms, and one 40,000-character word 14 ms instead of 0.93 s. Lines break exactly where they did.

</details>

<details>
<summary><strong>🧪 Testing</strong></summary>

- **Drop device journeys from the Flutter example.** The package script runs widget tests. The example no longer includes device integration tests or Patrol journeys. _Packages:_ ⚪ _canvist_flutter_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #266](https://github.com/canvist/canvist/pull/266)

</details>

## [0.2.1](https://github.com/canvist/canvist/releases/tag/v0.2.1) (2026-11-07)

Grouped release for `sdk`.

### 🚀 Feature

#### Conditional text: words that only some versions of a document keep

_Packages:_ 🟠 _@canvist/headless_, 🟠 _@canvist/web_, 🟠 _canvist-dart_, 🟠 _canvist_core_, 🟠 _canvist_extensions_, 🟠 _canvist_headless_, 🟠 _canvist_layout_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #251](https://github.com/canvist/canvist/pull/251)

The new `conditional` extension (in the full module) adds the `conditional` mark, for text that belongs in some versions of a document and not others: a sentence for one audience, or the handle a person goes by on one network when one post goes to several. Its `when` attribute is the host's own string, such as `"instagram threads"`; canvist never reads it, and the host decides what it means when it renders or exports a version.

- `setConditional({ when })`, `toggleConditional({ when })` and `unsetConditional` work on selected text; `insertConditional({ when, text })` writes conditional text at the caret.
- `isConditional` and `conditionalWhen` read the selection.
- The mark is not inclusive, so text typed after a conditional run is ordinary text, and the StarterKit theme tints conditional text.
- HTML writes and reads `<span data-type="conditional" data-when="…">`; Markdown keeps only the text.

`canvist_core::commands::insert_inline` is now public: it inserts text and embeds that carry their own marks over the selection.

### 🐛 Fixed

- **Remove the unmaintained pin-utils dependency from the HTTP stack.** Update Hyper from 1.8.1 to 1.12.0 within its existing compatible version range. This removes pin-utils, flagged by informational advisory RUSTSEC-2026-0441, without adding a cargo-deny exception. _Packages:_ 🟢 _canvist_dictation_relay_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #241](https://github.com/canvist/canvist/pull/241)

## [0.2.0](https://github.com/canvist/canvist/releases/tag/v0.2.0) (2026-11-04)

Grouped release for `sdk`.

### 💥 Breaking Change

#### Bound collaborative block tree nesting

_Packages:_ 🟢 _@canvist/headless_, 🔴 _canvist_collab_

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

#### Rename `canvist_editor` to `canvist_core`

_Packages:_ 🔴 _canvist_core_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #192](https://github.com/canvist/canvist/pull/192)

The editing engine (editor state, commands, selection motion, keymaps, input rules, and history) is now the `canvist_core` crate, and `canvist_headless` re-exports it as `canvist_headless::canvist_core`. Through the `canvist` crate it is `canvist::core`. Nothing else about the API changed, so updating the dependency and the paths is the whole migration:

```rust
// Before
// or, through the crate apps install
use canvist::core::Editor;
// After
use canvist_core::Editor;
use canvist_editor::Editor;
use canvist_headless::canvist_core::Platform;
use canvist_headless::canvist_editor::Platform;
```

### 🚀 Feature

#### Package `@canvist/canvas` for npm, starting from your own scene

_Packages:_ 🟠 _@canvist/canvas_, 🟠 _canvist_canvas_wasm_, 🟢 _@canvist/headless_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #170](https://github.com/canvist/canvist/pull/170)

`@canvist/canvas` is now an npm package like the other browser packages: a `package.json` with `repository`, `files`, and `exports`, a TypeScript build into `dist/`, and a tarball the release workflow checks. It is versioned with the SDK, and publishes once its npm name is bootstrapped and its trusted publisher set up.

- `mountCanvas(canvas, { scene })` starts from scene JSON, nested or flat, instead of always the demo scene. It defaults to one empty page; `demo: true` keeps the demo. Peers that start from the same scene share the same state, so merging them duplicates nothing.
- The handle gains `toJson()`, `encodeState()`, and `applyUpdate(update)`, to store a scene, start another canvas from it, and merge stored state.
- `canvist_canvas_wasm`: `App::with_scene(client, &scene)` and `App::encode_state()`, and `CanvasApp.create` takes the starting scene. `SceneJson` is re-exported from `@canvist/headless/scene`.
- `@canvist/headless`: `Registered`, `StarterKit`, and `Content` are now declared in its wasm-free type module, so a package that only needs the scene types (such as `@canvist/canvas`) type-checks without the WebAssembly built. Every entry point still exports them.

#### Release the SDK to every registry from one release pull request

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #125](https://github.com/canvist/canvist/pull/125)

Releases move from knope to monochange. One version covers every SDK package, and the release pull request publishes each one:

- The Rust crates `canvist_model`, `canvist_core`, `canvist_extensions`, `canvist_layout`, `canvist_collab`, and `canvist_headless` go to crates.io, and `@canvist/headless` goes to npm and JSR. All three registries use trusted publishing.
- The Android library goes to Maven Central as `io.github.ifiokjr:canvist-android`.
- The Swift package's `CanvistFFI.xcframework.zip`, its checksum, and `Canvist.swift` are attached to the GitHub release.
- The Dart packages are ready to reserve their pub.dev names. `canvist_flutter` now depends on `canvist: ^0.1.0` and resolves the local package through `pubspec_overrides.yaml`.

#### Add details, callouts, and math

_Packages:_ 🟠 _@canvist/headless_, 🟠 _canvist-dart_, 🟠 _canvist_extensions_, 🟠 _canvist_headless_, 🟠 _canvist_layout_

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

_Packages:_ 🟠 _@canvist/headless_, 🟠 _canvist-dart_, 🟠 _canvist_core_, 🟠 _canvist_extensions_, 🟠 _canvist_headless_, 🟠 _canvist_layout_, 🟠 _canvist_paint_, 🟠 _canvist_web_, ⚪ _canvist_canvas_, ⚪ _canvist_canvas_wasm_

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

#### Add find and replace, a table of contents, comments, block moves, and clear formatting

_Packages:_ 🟠 _@canvist/headless_, 🟠 _canvist-dart_, 🟠 _canvist_extensions_, 🟠 _canvist_headless_, 🟠 _canvist_layout_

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

_Packages:_ 🟠 _@canvist/headless_, 🟠 _canvist-dart_, 🟠 _canvist_core_, 🟠 _canvist_extensions_, 🟠 _canvist_headless_, 🟠 _canvist_layout_, ⚪ _@canvist/web_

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

_Packages:_ 🟠 _@canvist/headless_, 🟠 _canvist-dart_, 🟠 _canvist_core_, 🟠 _canvist_extensions_, 🟠 _canvist_headless_, 🟠 _canvist_headless_wasm_, 🟠 _canvist_layout_, 🟠 _canvist_model_, ⚪ _@canvist/web_, ⚪ _canvist_canvas_, ⚪ _canvist_canvas_wasm_, ⚪ _canvist_paint_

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

#### Ship every extension in `@canvist/headless/full`, a second WebAssembly module

_Packages:_ 🟠 _@canvist/headless_, 🟠 _canvist_extensions_, 🟠 _canvist_headless_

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

_Packages:_ 🟠 _@canvist/headless_, 🟠 _canvist_headless_, 🟠 _canvist_headless_wasm_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #136](https://github.com/canvist/canvist/pull/136)

`canvist_headless`'s new `scene` feature adds `SceneEngine` and `SceneDoc`. They load canvas scenes from JSON (flat or nested) or Yjs state, run canvas commands, edit inspector fields, transform scenes in transactions with undo, and export the page or chosen nodes as SVG or PNG with the renderer the canvas draws with. With `collab`, a scene shares and merges Yjs updates. Scene failures carry the existing stable error codes.

`@canvist/headless/scene` exposes the same in TypeScript, with `SceneJson` types for every node, property, paint, effect, and shape. It is a separate WebAssembly module, so the document entry point's size is unchanged.

#### Render documents on JavaScript servers with `@canvist/headless/ssr`

_Packages:_ 🟠 _@canvist/headless_, 🟠 _canvist_headless_, 🟠 _canvist_headless_wasm_, 🟠 _canvist_layout_, 🟢 _@canvist/web_, 🟢 _canvist_web_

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

#### Add `@canvist/headless`, the document model for JavaScript runtimes with no DOM

_Packages:_ 🟠 _@canvist/headless_, 🟠 _canvist_headless_wasm_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #110](https://github.com/canvist/canvist/pull/110)

Add `@canvist/headless` (`packages/canvist-headless`), canvist's document model for JavaScript runtimes with no DOM, over a new `canvist_headless_wasm` crate (wasm-bindgen, no `web-sys`).

- Loads in Node, Deno, and Bun from disk, and in Workers from an imported `WebAssembly.Module`. A `build` step emits JavaScript for npm, and CI installs the packed tarball as a dependency.
- Types come from the extension metadata (`src/extensions.generated.ts`, generated from the `canvist_extensions` snapshot): an engine's documents only offer the registered extensions' commands, queries, blocks, and marks, with argument types such as heading levels `1 | … | 6`. `tests/types.check.ts` pins this with `tsc --noEmit` and `@ts-expect-error`.
- The shared conformance fixtures pass in Node and Deno (30 of 30), alongside API tests that sync with JavaScript Yjs.
- `examples/server` is a Deno server that converts Markdown to JSON over HTTP and runs a y-websocket-compatible sync endpoint, tested end to end with real Yjs clients.
- `bench/overhead.ts` records per-call overhead and the wasm size against budgets.

#### Add images, YouTube and Twitch videos, audio, and file attachments

_Packages:_ 🟠 _@canvist/headless_, 🟠 _canvist-dart_, 🟠 _canvist_extensions_, 🟠 _canvist_headless_, 🟠 _canvist_layout_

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

#### A native rich-text editor for React Native

_Packages:_ 🟠 _@canvist/headless_, 🟠 _@canvist/react-native_, 🟠 _canvist_ffi_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #193](https://github.com/canvist/canvist/pull/193)

`@canvist/react-native` puts the iOS and Android `CanvistView`s in React Native apps as a Fabric component, not a WebView, so typing, input methods, autocorrect, dictation, selection handles, VoiceOver, and TalkBack work as they do in the native editors. Commands, queries, and documents are typed from the extensions you register, with the same API as `@canvist/web`, and calls go through a synchronous TurboModule, so a query answers at once:

```tsx
const { editor, props } = useCanvistEditor({ extensions: [bold, heading] });
const isBold = useEditorState(editor, (e) => e.query.isBold(), false);

<CanvistView {...props} style={{ flex: 1 }} />;
editor?.commands.toggleHeading({ level: 2 });
editor?.commands.toggleItalic(); // type error: italic is not registered
```

`CanvistEditor` wraps both in one component with `onReady` and `onUpdate`. A call from JavaScript into the editor takes 6 to 47 µs at p95 on an iOS Simulator and 210 to 344 µs on an Android emulator (Release builds); keystrokes never cross into JavaScript. The example app in `examples/react-native` is a notes screen with a formatting toolbar, and its Maestro flows run on a simulator and an emulator in CI.

- `@canvist/headless/native` is the typed editor over any host that runs canvist natively: a small synchronous bridge of names and JSON, with failures rethrown as `CanvistError`s. `@canvist/lynx` will share it.
- The Swift and Android libraries gain what JavaScript hosts share: `CanvistHostView`, a `CanvistView` started from an element's first props and reporting changes and focus; `HostedEditors`, a thread-safe registry of editors by id with failures as `[canvist:<code>] <reason>`; JSON ranges (`selectionJSON()`, `select(rangeJSON:)`); `CanvistView.onFocusChange`; and `ExtensionSet(names:)`.
- `platforms/apple/Canvist.podspec` builds the Swift package with CocoaPods.
- `canvist-android` compiles for the Kotlin 2.2 language and standard library, so apps on Kotlin 2.2, React Native 0.88's version, can use it.

#### Add mentions, hashtags, and emoji on a shared suggestion system

_Packages:_ 🟠 _@canvist/headless_, 🟠 _canvist-dart_, 🟠 _canvist_collab_, 🟠 _canvist_core_, 🟠 _canvist_extensions_, 🟠 _canvist_headless_, 🟠 _canvist_layout_, 🟠 _canvist_model_, ⚪ _@canvist/web_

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

_Packages:_ 🟠 _@canvist/headless_, 🟠 _canvist-dart_, 🟠 _canvist_extensions_, 🟠 _canvist_headless_, 🟠 _canvist_layout_, 🟠 _canvist_model_, ⚪ _@canvist/web_, ⚪ _canvist_canvas_, ⚪ _canvist_canvas_wasm_, ⚪ _canvist_paint_, ⚪ _canvist_web_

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

#### Edit every extension in the browser, and draw collaborators' carets

_Packages:_ 🟠 _@canvist/headless_, 🟠 _@canvist/web_, 🟠 _canvist_web_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #235](https://github.com/canvist/canvist/pull/235)

- `createEditor` from `@canvist/web/full` takes every extension canvist ships, not only the StarterKit: tables, callouts, math, media, ink, and the rest, laid out and painted on the canvas. It loads a third WebAssembly module (about 470 KB gzipped, against 340 KB for the StarterKit build), so StarterKit editors never download it. The entry point also exports everything `@canvist/web` does, every extension, and `allExtensions`.
- `editor.caretRectAt(position)` is where a caret at `position` is drawn, in document coordinates, or `null` when the document has no such position or it isn't laid out. Hosts draw other people's carets with it; the collaboration guide shows how.
- `@canvist/headless/extras` exports the extensions beyond the StarterKit and `allExtensions` on their own, without a WebAssembly module.
- `canvist_web` has a `full` feature: every extension, the emoji table, and the layout for tables, ink, kinetic text, and the theme's blocks and marks beyond the StarterKit.

#### Add `@canvist/web`, the canvas editor for the browser, with a fonts plugin

_Packages:_ 🟠 _@canvist/headless_, 🟠 _@canvist/web_, 🟠 _canvist_headless_, 🟠 _canvist_layout_, 🟠 _canvist_web_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #137](https://github.com/canvist/canvist/pull/137)

- `@canvist/web` and `canvist_web` paint the document on an opaque Canvas2D context with HiDPI backing stores, dirty-rectangle repaints, and baselines and backgrounds snapped to the browser's own pixel grid. `createEditor` types commands, queries, and plugin APIs from what you register.
- Text is measured by the browser: `measureText` advances with kerning placed as shapers place it, line boxes read from the DOM, family lists resolved to the face the DOM uses, and DOM ranges for Arabic and for Firefox's fractional sizes. The canvas wraps where server-rendered HTML does.
- `@canvist/web/fonts` loads faces from URLs or bytes with `unicode-range` and `font-display`, builds metric-compatible fallbacks, lists local fonts through `queryLocalFonts`, and writes the same faces as `@font-face` CSS for SSR.
- `canvist_layout`: `TextMeasurer` batches carry line-box requests that a measurer may answer; `DocumentLayout::forget_fonts` relays out only the blocks a loaded face affects; `measure_stats`, `line_ranges`, `fonts`, and `font_metrics`; kerning between adjacent segments; `chromium_breaks`; border widths snapped to device pixels; `Theme::starter_kit_with` for dark and custom-font themes, and `Chrome::background`. `to_html` now sets the background and `text-spacing-trim: normal`, the StarterKit code stack no longer names `ui-monospace`, and graphemes come from the editor's segmenter. `ParleyMeasurer` sets a variable font's optical size to the font size, as browsers do.
- `canvist_headless`: `Doc::edit` runs editor calls with a host's clock and line navigator, and `Doc::command_named` resolves a named command.
- `@canvist/headless` exports its generated extension descriptors at `@canvist/headless/extensions`, with no WebAssembly.

#### A native rich-text editor for Lynx

_Packages:_ 🟠 _@canvist/lynx_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #198](https://github.com/canvist/canvist/pull/198)

`@canvist/lynx` puts the iOS and Android `CanvistView`s in Lynx apps as a `<canvist-editor>` element, with the same typed API as `@canvist/web` and `@canvist/react-native`: `CanvistEditor`, `useCanvistEditor`, and `useEditorState` in ReactLynx, and commands, queries, and documents typed from the extensions you register. Calls go through a synchronous `CanvistEditors` native module, which answers with a JSON envelope because Lynx reports native exceptions to the host rather than to JavaScript; failures still arrive as `CanvistError`s with their codes.

On iOS, the `CanvistLynx` pod registers the element and provides `CanvistLynxModule`; on Android, `CanvistLynx.behavior()` and `CanvistLynx.registerModule()` do the same. Both build on the `CanvistHostView` and `HostedEditors` that React Native uses.

`examples/lynx` is the notes screen from the React Native example in ReactLynx, with iOS and Android host apps; its Maestro flows run on a simulator and an emulator in CI. A call from JavaScript into the editor takes 50 to 400 µs at p95 on an iOS Simulator and 260 to 610 µs on an Android emulator (Release builds, averaged over batches, as Lynx's JavaScript engine has no high-resolution clock).

#### Read-only editors, placeholders, and menus that follow the selection

_Packages:_ 🟠 _@canvist/react_, 🟠 _@canvist/vue_, 🟠 _@canvist/web_, 🟠 _canvist_web_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #156](https://github.com/canvist/canvist/pull/156)

`@canvist/web` gains the editor features TipTap users reach for first.

- **`editable`**: `createEditor(element, { editable: false })` and `editor.setEditable(editable)` make an editor read-only. People can still select with the pointer and navigation keys and copy, but typing, pasting, cutting, and dropping change nothing, no caret shows, and the field has `aria-readonly`. Commands and the API still change the document, as in TipTap. `editor.editable` reads it.
- **`placeholder`**: dimmed text where the first line starts while the document is empty, set in the body font and line height so it sits where typing begins, and the field's `aria-placeholder`. `editor.setPlaceholder(text)` changes it, and `editor.isEmpty` reports an empty document.
- **`@canvist/web/menus`**: `bubbleMenu(editor, element, options)` keeps an element over selected text, and `floatingMenu` beside the caret on an empty line. They follow edits, scrolling, and resizing, flip to the other side when there is no room, keep the editor's focus when pressed, and take `placement`, `offset`, `padding`, and `shouldShow`. `placeMenu(element, rect, options)` is the positioning on its own.
- **Selection geometry**: `editor.selectionRect()` is the selection's bounding box in document coordinates, `editor.toClientRect(rect)` converts to viewport coordinates, and `editor.blockText()` is the text of the block holding the selection. `caretRect()` and `selectionRect()` now lay out first when an edit is waiting for the next frame, so they describe the edited document.
- **Focus**: `editor.focused` reads focus, and `subscribe` listeners also hear about focus and `editable` changes.
- `@canvist/react` and `@canvist/vue`: `CanvistEditor`'s `editable` and `placeholder` props follow their values, and `BubbleMenu` and `FloatingMenu` components wrap the menus.

#### React and Vue bindings, and hydrating server-rendered HTML

_Packages:_ 🟠 _@canvist/react_, 🟠 _@canvist/vue_, 🟠 _@canvist/web_, ⚪ _canvist_headless_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #141](https://github.com/canvist/canvist/pull/141)

- `@canvist/react` adds `useCanvistEditor`, `useEditorState` (through `useSyncExternalStore`), and `<CanvistEditor />`. `@canvist/vue` adds the same composables and a component that emits `ready` and `update`. Both are typed from the extensions and plugins you register.
- `editor.subscribe(listener)` in `@canvist/web` calls back after every document or selection change.
- `createEditor` hydrates server-rendered HTML: given an element holding canvist's `.cv-doc` markup, it reads the document from it, keeps it on screen until fonts settle, and swaps in the canvas in one frame, with no layout shift.
- `examples/web` shows a plain page, React, Vue, and a page rendered by the new `ssr_page` example in `canvist_headless`, with Playwright tests in every browser.

#### Fit the web editor in its 350 KB budget

_Packages:_ 🟢 _@canvist/web_, 🟢 _canvist_core_, 🟢 _canvist_headless_, 🟢 _canvist_web_, 🟠 _canvist_layout_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #137](https://github.com/canvist/canvist/pull/137)

- `@canvist/web` now ships 349.8 KB gzipped, measured as an app bundles it (`npm run size`, enforced in CI). The WebAssembly module is optimized without inlining, which gzips smaller.
- `canvist_layout::css_number` formats CSS numbers without `core`'s float formatting, which no longer links into the module.
- `EditorState::change` and `InputRule::new` keep one copy of their logic instead of one per command and rule, and `Engine::metadata` is built on first use.

#### Collaborate over y-websocket out of the box with `@canvist/web/collab`

_Packages:_ 🟠 _@canvist/web_, 🟠 _canvist_core_, 🟠 _canvist_headless_, 🟠 _canvist_web_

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

_Packages:_ 🟠 _@canvist/web_, 🟠 _canvist_headless_, 🟠 _canvist_web_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #140](https://github.com/canvist/canvist/pull/140)

- Text arrives through `EditContext` in Chromium, with the paragraph and caret bounds the platform's input methods need, and through a hidden textarea everywhere else. `input: "textarea"` forces the textarea, as a kill switch for `EditContext` problems.
- Compositions from input methods and dead keys show as preedit text and commit in place. Key bindings follow the platform (`Mod` is Cmd on Apple devices), detected from the browser or set with `platform`.
- Click, Shift-click, double-click, and triple-click select; dragging extends by the unit the press selected. Copy, cut, and paste carry HTML and plain text; the selection can be dragged to move or copy it, and drops from other applications land where they fall.
- A visually hidden copy of the document, the same semantic HTML the server renders, is refreshed on idle for screen readers and find-in-page.
- Every input event is painted in its own task. `editor.inputLatency()` reports input-to-paint times; the browser tests hold their 95th percentile under 8 ms and type a 1,000-key burst without dropping a key.
- `Engine::with_platform` in `canvist_headless` chooses what `Mod` means in key bindings.

#### Add editor views, server rendering, and key platforms to the Dart package

_Packages:_ 🟠 _canvist-dart_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #152](https://github.com/canvist/canvist/pull/152)

- `doc.view(measurer)` returns an `EditorView`: incremental layout of the document, a display list per frame (`frame`, which returns no display when nothing changed), keys, typing, IME composition, the text an input method edits, pointer and handle selection, clipboard formats, typed commands with wall-clock undo grouping, caret and selection geometry, and accessibility text. It shares the document, so commands run on the `Doc` and collaborators' updates reach the layout too.
- `TextMeasurer` is the host's half of layout: Rust calls it synchronously, once per relayout batch, through a `NativeCallable`. `FixedMeasurer` gives predictable layout for tests and servers. A measurer that throws fails the view call that needed it.
- `doc.toHtml(width)`, `doc.toSvg(width)`, and `doc.serverDisplay(width)` render on the server, as the editor lays out.
- `EngineBuilder.build` and `Engine.starterKit` take a `KeyPlatform`, so `Mod` is Cmd on Apple devices.
- Budgets for a keystroke through a view to its next frame (250 µs at 10,000 paragraphs, measured at about 65 µs) and an unchanged frame.

#### Report an engine's key platform and keep shared undo in the shared history

_Packages:_ 🟠 _canvist-dart_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #167](https://github.com/canvist/canvist/pull/167)

- `Engine.platform` says which platform's key bindings an engine follows.
- An `EditorView` on a shared document sends `Mod-z`, `Mod-Shift-z`, `Mod-y`, and the `undo` and `redo` commands through the shared history, so undo never reverts a collaborator's changes.
- `EditorView.caretRect` and `selectionEnds` lay out the blocks they need, so a host can scroll to a caret far outside the viewport.

#### Add `canvist`, a pure Dart package, and rebuild `canvist_flutter` on it

_Packages:_ 🟠 _canvist-dart_, 🟠 _canvist_flutter_, 🟠 _canvist_headless_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #113](https://github.com/canvist/canvist/pull/113)

Add `canvist`, a pure Dart package (`platforms/dart`, no Flutter) over `canvist_headless`, and rebuild `canvist_flutter` on top of it.

- The Rust adapter (`canvist_dart`, formerly `canvist_flutter`) binds `canvist_headless` through flutter_rust_bridge and is compiled by the Dart build hook, so `dart run`, `dart test`, and `dart build cli` work on macOS and Linux with the Dart SDK alone. A small loader finds the library through the Dart VM's native-assets mapping, which flutter_rust_bridge's file-name loader cannot.
- `EngineBuilder.add(Extensions.bold)` returns typed handles, generated from the extension metadata, whose methods return typed `Command`s and `Query<T>`s. Engines, documents, formats, UTF-16 positions, snapshots, `CanvistException` with shared `ErrorCode`s, and the Yjs peer and y-sync server API mirror the Rust and TypeScript packages.
- `dart test` passes the shared conformance fixtures (30 of 30), API tests, and an end-to-end test of the `dart:io` example server (Markdown conversion plus a y-websocket endpoint) with two peers over WebSockets. A new `dart` workflow runs them on Linux and macOS without Flutter.
- `canvist_flutter` now depends on and re-exports `canvist`; its example app and integration tests use the real engine instead of the placeholder handle.
- `Engine::named` registers StarterKit extensions by name, shared by the TypeScript and Dart bindings.

#### Paint ink strokes on iOS, Android, and in Flutter

_Packages:_ 🟠 _canvist-dart_, 🟠 _canvist_ffi_, 🟠 _canvist_flutter_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #179](https://github.com/canvist/canvist/pull/179)

Display lists now carry ink strokes past the web canvas to the native and Flutter hosts.

- `canvist_ffi` adds `DisplayItem::Stroke` with the stroke's points, width, colour, and bounds. The iOS and Android `DisplayPainter`s draw it as a polyline with round caps and joins.
- `canvist-dart` adds `ViewItemKind.stroke`, with `ViewItem.points` as `x, y` pairs and `ViewItem.lineWidth`. The item's rectangle bounds the points and caps.
- `canvist_flutter`'s `DisplayPainter` draws strokes the same way. A stroke of one point is a dot.

#### Add `canvist`, the one crate to install for canvist in Rust

_Packages:_ 🟠 _canvist-rust_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #190](https://github.com/canvist/canvist/pull/190)

`cargo add canvist` replaces adding `canvist_headless`, `canvist_extensions`, `canvist_core`, and the rest one by one. Each engine crate is a module of `canvist`, so `canvist_headless::Engine` is `canvist::headless::Engine`, and Cargo features choose the parts a build compiles.

- Default: `headless` and `starter-kit`, which is what a server, a script, or a test needs. `canvist::model`, `canvist::core`, and `canvist::extensions` are in every build.
- `extras` and `full` add every extension beyond the StarterKit; `collab`, `journal`, and `ssr` turn on the matching `canvist_headless` features and add `canvist::collab`.
- `layout` and `parley` add `canvist::layout`; `canvas`, `paint`, `png`, and `gpu` add the design canvas (`canvist::scene`, `canvist::canvas`, `canvist::paint`); `headless-scene` adds `canvist::headless::SceneEngine`.

#### Add `canvist_canvas`, the canvas's headless interaction core

_Packages:_ 🟠 _canvist_canvas_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #133](https://github.com/canvist/canvist/pull/133)

`canvist_canvas` turns pointer, wheel, and key input into scene edits, with no UI of its own. Hosts feed it input and draw the scene and its overlay.

- A camera with zoom about a point, momentum, and pinch; an R-tree spatial index; and exact hit testing by fill, stroke, and text layout.
- Selection, marquee, transform handles that keep scale out of the transform, and snapping with guides.
- Tools for selection, panning, shapes, frames, the pen, and text, registered as typed extensions alongside commands and inspector fields. Machine-readable metadata describes them for bindings and agents.
- Auto-layout, constraints, and text frames laid out with `canvist_layout`.

#### Render the canvas, and edit text frames with the real text editor

_Packages:_ 🟠 _canvist_canvas_, 🟠 _canvist_canvas_wasm_, 🟠 _canvist_core_, 🟠 _canvist_paint_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #134](https://github.com/canvist/canvist/pull/134)

`canvist_paint` (new) draws a canvas page through one `Painter` contract. Backends:

- vello on wgpu: WebGPU in browsers, and Metal, Vulkan, and DX12 natively;
- `vello_cpu`, for PNG export and the browser fallback;
- SVG, with text kept as text.

The scene walker culls to the viewport and has level of detail. Text is shaped with parley and the bundled Atkinson Hyperlegible font, so a frame wraps the same on the canvas, in a PNG, and in SVG. With 10,000 nodes on screen, encoding a GPU frame takes about 1 ms and a 1080p CPU frame about 4 ms.

`canvist_canvas` adds `TextSession` (feature `editor`). It opens a text frame in a `canvist_core::Editor`, places the caret where you click, draws the caret and selection in the overlay, and hands the document back on close. It also adds `Canvas::tool_named`.

`canvist_core` adds `Editor::into_state`, so a host that lent a document to an editor can take it back.

`canvist_canvas_wasm` (new, unpublished) runs the canvas in the browser on WebGPU with a CPU fallback, behind the `@canvist/canvas` demo.

#### Collaborate on canvas scenes with `SceneBinding`

_Packages:_ 🟠 _canvist_collab_, 🟠 _canvist_scene_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #131](https://github.com/canvist/canvist/pull/131)

A new `scene` feature adds `SceneBinding`, which mirrors `canvist_scene` steps to a Yjs document and back with the same guarantees as the document binding: exact collaborative undo of your own changes, reordering of updates that arrive early, and convergence however updates interleave.

- Each node is a `Y.Map` in one flat `"nodes"` map. Its position is an atomic `[parent, key, clock, client, previousParent]` register, and each property is its own last-writer-wins entry.
- Text frames keep their text inside the scene's Yjs document, in exactly the document binding's shape, so creating a frame with its first paragraph is one atomic change.
- Orphans, unknown types, and nodes their parent rejects are hidden but kept. When concurrent moves form a cycle, the later move loses.
- The block binding's mirror is split from its Yjs document so both bindings share it. `Binding`'s API is unchanged.

`canvist_scene` gains `Transaction::text_external`, which applies a collaborator's text change to a text frame through the frame's own document, and `Prop::fits`, which checks a property value against a node kind.

#### Add `canvist_cloud`, starting with Sync: a multi-tenant y-sync relay

_Packages:_ 🟠 _canvist_collab_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #116](https://github.com/canvist/canvist/pull/116)

- Stock `y-websocket` and Hocuspocus clients connect to `/v1/sync/{document}` and `/v1/hocuspocus`, with presence, read-only sessions, and per-document access from short-lived HS256 tokens that API keys mint.
- Documents persist to Postgres as merged Yjs updates, compact into snapshots, and leave memory once idle. Updates that write outside the `blocks` root or put bare values in it are refused.
- Debounced, signed `document.updated` webhooks; REST endpoints to list, read, write, and delete documents; health and readiness probes; and a graceful shutdown that persists every room.
- `canvist_collab::Reorder` is now public, so hosts with a bare yrs document apply out-of-order updates safely.

#### Add `canvist_collab`, the Yjs collaboration binding for `canvist_model` documents

_Packages:_ 🟠 _canvist_collab_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #89](https://github.com/canvist/canvist/pull/89)

- `Binding` translates committed steps into yrs operations (UTF-8 offsets become UTF-16) and remote yrs events into steps, with no tree diffing. A keystroke costs about 2 µs each way, independent of document size.
- A documented Yjs schema (`Y.Map` blocks, `Y.Text` with marks as formatting and embeds as values, nested `Y.Array`s) that JavaScript Yjs peers read and write directly.
- Out-of-order and duplicate updates converge: updates wait until what they build on arrives, working around yrs 0.27–0.28 integrating them early.
- Blocks that break the schema are hidden, not deleted, and reappear once valid. Concurrent moves of one block keep the copy with the smallest yrs item id.
- Shared undo and redo through a yrs `UndoManager` scoped to local changes, with explicit step grouping.
- Property tests for 2- and 4-peer convergence under reordered and duplicated delivery, a Deno test against JavaScript `yjs`, measurements of concurrent-split behaviour, and `divan` benchmarks.

#### Add syncing, presence, and a swappable history trait to `canvist_collab`

_Packages:_ 🟠 _canvist_collab_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #96](https://github.com/canvist/canvist/pull/96)

- `SyncSession` speaks the y-sync protocol (sync step 1 and 2, updates, awareness) over any transport, framed for y-websocket servers or for Hocuspocus, including its authentication step.
- `Presence` publishes the local user and selection through Yjs awareness as relative positions, in y-prosemirror's state shape, and resolves other peers' carets into `Collaborator`s.
- `History` is the trait an editor uses for undo; `Binding` implements it with a yrs `UndoManager` that only undoes local changes.
- Tests sync through a yrs relay server and through a real Hocuspocus server with a JavaScript `HocuspocusProvider`, carets included.

#### Add `canvist_headless`, the document model and editing engine with no UI

_Packages:_ 🟠 _canvist_collab_, 🟠 _canvist_core_, 🟠 _canvist_headless_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #108](https://github.com/canvist/canvist/pull/108)

Add `canvist_headless`, the canvist document model and editing engine with no UI, for servers, scripts, and tests.

- `Engine` registers extensions once (with typed handles) and is `Send + Sync`; each `Doc` is `Send`. Load and export ProseMirror/TipTap JSON, HTML, Markdown, and plain text, run typed or named commands against explicit selections, answer queries, paste, undo, and take `Snapshot`s.
- `Position` addresses text by block path and UTF-16 offset, the same in every language. `ErrorCode` gives every failure a stable name.
- The `collab` feature makes a `Doc` a Yjs peer and a y-sync server endpoint (`receive_sync` returns the reply and what to relay), and `validate` reports shared content the schema rejects. The `ssr` feature adds a `Renderer` for HTML and SVG through `canvist_layout` and `parley` with a bundled font. The default build has neither.
- `conformance/` holds language-neutral fixtures (input, operation script, expected output) that every binding runs; the Rust runner passes all 30.
- `canvist_core`: `Editor::apply_external` and `EditorState::apply_external` let a collaboration binding change the editor's own document, so a shared document is held once.
- `canvist_collab`: `Binding::rejected_blocks` counts shared items the schema hides, and the `sync` feature makes `Binding` and `SyncSession` `Send + Sync`.

#### Add clipboard formats to `canvist_extensions` behind the `clipboard` feature

_Packages:_ 🟢 _canvist_core_, 🟠 _canvist_extensions_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #94](https://github.com/canvist/canvist/pull/94)

Add clipboard formats to `canvist_extensions` behind the `clipboard` feature (part of `starter-kit`).

- `clipboard::to_html`, `to_markdown`, and `to_plain_text` serialize a copied `Slice` in the markup TipTap renders and in CommonMark with GitHub task lists and strikethrough.
- `clipboard::from_html`, `from_markdown`, and `from_plain_text` parse pasted content back into a schema-valid slice: unknown markup degrades to text, bare paragraphs inside lists gain list items, and Google Docs' inline `font-weight`, `font-style`, and `text-decoration` styles become marks.
- The parsers are small and hand-written, adding no dependencies and no HTML5 or CommonMark engine to WebAssembly builds.
- `canvist_core`'s paste keeps the type of an open first block pasted into an empty block and keeps an explicit empty last block.

#### Dictation: drafts that show faint at the caret and settle into the document

_Packages:_ 🟠 _canvist_core_, 🟠 _canvist_ffi_, 🟠 _canvist_headless_, 🟠 _canvist_layout_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #229](https://github.com/canvist/canvist/pull/229)

Speech now becomes text the way people expect from live captions: the words still being said appear at the caret, rewrite themselves as the speech model changes its mind, and settle into the document once they're final.

`canvist_core` adds `Editor::dictate`, which takes each segment of speech as a `Transcript::Partial` or `Transcript::Final`. Provisional text never enters the document: it isn't sent to collaborators, saved, exported, or added to history. Final segments are inserted at the caret in segment order, each as its own undo step (`EditKind::Dictation`). Segments join the text around them with one space, except before punctuation and after opening brackets and quotes, and the first transcript replaces a selection as typing does. `EditorState::dictation` reports the draft (`Dictation::provisional`) and the text inserted a moment ago (`Dictation::settling`), mapped through every later change. `Editor::stop_dictation` drops the draft.

`canvist_layout` adds `DocumentLayout::set_provisional`, behind the new `provisional` feature (on by default; the browser editor turns layout's defaults off, so it carries none of it). The block holding the draft is laid out with it inserted, so the text after it reflows as it will once the text is final, while every query (hit testing, carets, selections, line navigation, slots, and line ranges) stays in document offsets. A caret where the draft sits shows after it. The draft is drawn at 45% opacity and breathes gently while the animation clock runs. `DisplayOptions::settling` fades newly final text into ink over 450 ms. Without a clock, as for reduced motion, the draft is steady and final text is solid at once.

`canvist_headless` adds `Doc::stop_dictation`.

`canvist_ffi` adds `Editor.dictate(segment, text, isFinal)`, `stopDictation()`, and `dictationDraft()` for the iOS and Android bindings, `EditorChange.dictation`, and `Editor.setAnimations` with `Frame.animated`, so a view that asks for a frame on each display refresh animates drafts, settling text, and kinetic text. Animations are off until the view turns them on.

Revising a draft relays out its paragraph in about 29 µs in a 10,000-paragraph document, and a native frame after a revision takes about 30 µs.

#### Add `canvist_core`, the platform-agnostic editing engine

_Packages:_ 🟠 _canvist_core_, 🟠 _canvist_model_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #90](https://github.com/canvist/canvist/pull/90)

Add `canvist_core`, the platform-agnostic editing engine, and `Transaction::allocate_id` in `canvist_model` so commands can create blocks inside a transaction.

- `EditorState` holds the document, selection, stored marks, and IME composition. Every change goes through `EditorState::change` or `EditorState::apply_steps`, which map the selection and composition, clear stale stored marks, and keep the document non-empty.
- Commands as plain functions: typing with mark inclusivity, deleting by grapheme, word, line, or document (joining blocks and lifting out of containers at block boundaries), marks, select all, block selections, and IME composition.
- Selection motion by grapheme cluster and word (UAX #29), line, and document, treating embeds and atomic blocks as single stops. Vertical motion goes through the `LineNavigator` trait, with a paragraph-based fallback for headless use.
- An outline notation for before/after command tests.

#### Add the `Editor`: history, keymaps, input and paste rules, and the `Extension` trait

_Packages:_ 🟠 _canvist_core_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #92](https://github.com/canvist/canvist/pull/92)

- `Editor` and `EditorBuilder` assemble the schema, commands, key bindings, and rules from extensions, sorted by priority, and route every update through one place that runs extension fix-ups and records history.
- `History` is the boundary the collaboration crate replaces; `UndoHistory` groups typing (including IME composition) and deletions by time (500 ms by default), keeps other edits as their own steps, restores the selection, and limits depth.
- `Keymap` parses ProseMirror-style bindings such as `Mod-Shift-z`, with `Mod` meaning Cmd on Apple platforms and Ctrl elsewhere. `BaseKeymap` binds each platform's standard caret, deletion, Enter, select-all, and Escape keys.
- `InputRule` rewrites text as it is typed (block type, wrapping, marks, text replacement, and atomic blocks), runs only on whitespace or punctuation, and skips code blocks. Backspace right after a rule restores the typed text. `PasteRule` formats pasted text, for example into links.

#### Settle the `LineNavigator` interface that `canvist_layout` implements

_Packages:_ 🟠 _canvist_core_, 🟢 _canvist_extensions_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #103](https://github.com/canvist/canvist/pull/103)

- `LineNavigator` now has `vertical(&mut self, doc, from: Caret, direction: VerticalDirection, goal_x: Option<f32>) -> Result<Option<VerticalMotion>, NavigationError>` and `line_edge(&mut self, doc, at: Caret, edge: LineEdge) -> Result<Caret, NavigationError>`. Methods take `&mut self` so layout can measure blocks lazily, and return errors instead of guessing when it cannot.
- `Caret` pairs a point with an `Affinity` (`Upstream` or `Downstream`), so the offset where a line soft-wraps can be the end of one line or the start of the next. `EditorState::affinity` tracks it: line and vertical motion set it, and every other change resets it to `Downstream`.
- `Env` holds the navigator mutably. Build one with `Env::new(now, &mut navigator)`, or `Env::headless(now)` for the `ParagraphNavigator` fallback. `Editor` methods now take `&mut Env`.
- `EditorError::Navigation` carries a navigator's error.

#### Add structural editing commands to `canvist_core`

_Packages:_ 🟠 _canvist_core_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #91](https://github.com/canvist/canvist/pull/91)

- Enter splits text blocks (a heading continues as a paragraph at its end), and Backspace and Delete join blocks across containers, adopting the rest of a joined list item or quote.
- Block types, block attributes, wrapping and lifting (such as blockquotes), and atomic blocks such as horizontal rules.
- Lists generic over list and item types: split, indent, outdent, join with the previous item, wrap, and toggle, converting between list types in place while keeping block ids.
- `Slice` for copy, cut, and paste: copying keeps partly selected containers around their children, and pasting merges open text at both ends and converts or flattens blocks the destination does not accept.
- Property tests that random command sequences keep every invariant and that every update's inverse restores the document exactly.

#### Add `canvist_extensions`, the StarterKit, with one Cargo feature per extension

_Packages:_ 🟠 _canvist_core_, 🟠 _canvist_extensions_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #93](https://github.com/canvist/canvist/pull/93)

Add `canvist_extensions`, the StarterKit, with each extension behind its own Cargo feature.

- Nodes: `Document`, `Paragraph`, `Heading`, `Blockquote`, `CodeBlock`, `HardBreak`, `HorizontalRule`, `BulletList`, `OrderedList`, `ListItem`, and `TaskList`, with TipTap's names, key bindings, and Markdown-style input rules.
- Marks: `Bold`, `Italic`, `Underline`, `Strike`, `Code`, and a non-inclusive `Link` with autolinking and linking on paste.
- Functionality: `History` keys and `TrailingNode`.
- `canvist_core` gains `UndoInputRule` (Backspace takes back an input rule before any other Backspace binding), `lift_empty_block`, and a public `wrap_in_list`, and its hot paths avoid scanning sibling lists so a keystroke costs the same at 100 or 100,000 blocks.
- A scripted-typing harness (`"## Hi⏎- one⏎two⇥"`) with JSON snapshots, property tests that random keystroke scripts keep every invariant and undo and redo exactly, and `divan` keystroke benchmarks at 100, 10,000, and 100,000 blocks.

#### Add the headless, typed extension API (architecture Decision 8)

_Packages:_ 🟠 _canvist_core_, 🟠 _canvist_extensions_, 🟠 _canvist_model_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #102](https://github.com/canvist/canvist/pull/102)

- `canvist_model`: `Document::savepoint`, `rollback_to`, and `release`. A rollback restores the content, the version counter, every block revision, and id allocation exactly, so a dry run leaves layout caches warm. Savepoints nest.
- `canvist_core`:
  - `EditorBuilder::add` returns an extension's typed handle, behind `TypedExtension` and an unforgeable `Registration`.
  - `CommandSpec` and `QuerySpec` declare named commands and queries with typed, checked arguments (`Field`, `ValueType`). `Editor::run_named`, `command_named`, and `query` serve dynamic hosts, and `Editor::metadata` and `metadata_json` describe every node, attribute, command, and query for binding generators.
  - `Editor::can` and `EditorState::dry_run` answer whether a command would apply without changing anything. `Editor::chain` runs commands all or nothing as one undo step, and `EditorState::atomic` backs it.
  - `Extension::commands` now returns `CommandSpec`s, and `queries` and `nodes` are new.
  - Input rules run only when the typed character can complete their pattern, and unanchored rules search a bounded `Lookback` (64 bytes by default, or the current word for autolinks). A keystroke at the end of a long line no longer scans 500 bytes per rule.
- `canvist_extensions`: every extension has a typed handle (`HeadingHandle::toggle(HeadingLevel::H2)`, `MarkHandle::is_active`, `LinkHandle::href`, ...), argument-checked commands, queries, and node metadata. `StarterKit::add_all` returns all the handles.

#### Add canvist_desktop, the editor for macOS, Windows, and Linux

_Packages:_ 🟠 _canvist_desktop_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #162](https://github.com/canvist/canvist/pull/162)

`canvist_desktop` (new) is a native rich-text editor component for any winit app. `DesktopEditor` lays a `canvist_headless` document out with `canvist_layout` and parley, paints it through `canvist_paint` (vello on the GPU, `vello_cpu` for PNGs), and takes input as `InputEvent`s, so tests drive it headlessly:

- keys, with `Mod` as Cmd on macOS and Ctrl elsewhere, input rules, paging, and the clipboard shortcuts;
- input methods: preedit text underlined in place, and `ime_area()` for the candidate window;
- the clipboard: HTML and plain text out, HTML preferred on paste;
- mouse and trackpad selection: click, double and triple click, Shift-click, drag, and autoscroll;
- scrolling and high-DPI, with only the visible blocks laid out and painted;
- an AccessKit tree of text runs with character positions, and screen reader actions;
- system fonts, plus `register_font` for fonts loaded from bytes;
- typed commands from the engine's handles.

The `winit` feature (default) adds `winit::EditorWindow`, which embeds the editor in any winit app (vello on wgpu, the system clipboard, IME placement, and the AccessKit adapter), and `winit::run` for a window that holds only the editor. The `collab` feature joins y-websocket and Hocuspocus rooms with `connect` and `receive_sync`.

A keystroke's frame takes about 0.14 ms at 10,000 paragraphs, under a 4 ms budget. `examples/desktop` is a small Markdown editor with a toolbar, open and save, and live collaboration.

#### Add the dictation protocol and a self-hostable relay

_Packages:_ 🟠 _canvist_dictation_, 🟠 _canvist_dictation_relay_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #230](https://github.com/canvist/canvist/pull/230)

Dictation streams speech to a relay and gets text back as drafts that rewrite themselves and finals that never change again (`docs/internal/dictation.md`).

- `canvist_dictation`: the wire protocol every client and the relay share. `ClientMessage` (`start`, `stop`), `RelayMessage` (`ready`, `partial`, `final`, `error`, `done`), `ErrorCode`, JSON encoding, and the audio format: 16 kHz mono PCM16. It depends only on serde and serde_json.
- `canvist_dictation_relay`: the `canvist-dictation` server. It serves `GET /v1/dictation` to clients holding an HS256 token with the `dictation` scope, and drives OpenAI's Realtime transcription API, Deepgram's streaming API, or a local model on vLLM, each at a configurable base URL. An energy voice activity detector ends turns for providers that need it. An optional polish pass through Claude or any Chat Completions-compatible model tidies each segment, falling back to the raw transcript when it fails or takes longer than its timeout. Finals always reach the client in segment order. Sessions have duration, idle, and frame-size limits, and shut down gracefully.

#### A native rich-text editor for Android

_Packages:_ 🟠 _canvist_ffi_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #176](https://github.com/canvist/canvist/pull/176)

`canvist-android` now ships `CanvistView`, a rich-text editor over the canvist engine. It paints on a `Canvas`, measures with `Paint`, and takes text through its own `InputConnection`, so Gboard composition, autocorrect, suggestions, and hardware keyboard shortcuts work as they do in an `EditText`. It also has selection handles with a magnifier, a floating text toolbar with formatting, TalkBack support through an `AccessibilityNodeProvider`, and scrolling with fling. Typed handles for every extension come from `StarterKit` and `Extensions`:

```kotlin
val kit = StarterKit()
val view = CanvistView(context, kit.extensions)
view.editor.load(DocFormat.MARKDOWN, "# Hello")
view.editor.run(kit.bold.toggleBold())
```

The sample app is now a full editor with a formatting toolbar and two editors collaborating.

#### Dictate into the Android editor

_Packages:_ 🟠 _canvist_ffi_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #232](https://github.com/canvist/canvist/pull/232)

`canvist-android` can now turn speech into text at the caret, as the iOS package does. The words still being said show faint, rewrite themselves as the speech model revises them, and settle into ink once final. Drafts never enter the document.

- **`CanvistDictation`** dictates into a `CanvistView`, or into an editor without a view, with its `state` as a `StateFlow` (`Idle`, `Connecting`, `Listening`, `Finishing`, `Failed`). Sessions run in the `CoroutineScope` you pass, so they end with your screen. `stop()` lets the last words become final; `cancel()` drops them. A session that fails, ends, or loses its scope leaves no draft behind.
- **`RelayDictationSource`** streams the microphone as 16 kHz PCM16 to canvist's dictation relay over an OkHttp WebSocket, authorized with a token your server mints.
- **Calls and headsets.** A session holds audio focus. Losing it, to a call or another app recording, finishes the session as `stop()` does, so the words already said become final. A microphone connecting or disconnecting moves capture to the new route and keeps the session, or finishes it cleanly when capture can't restart.
- **`OnDeviceDictationSource`** uses Android's `SpeechRecognizer`, preferring the on-device recognizer on Android 12 and newer, and restarts it after each pause until the session stops. It has no polish pass.
- **Permissions.** The library asks for no permissions. Apps add `RECORD_AUDIO` (and `INTERNET` for the relay) and ask for the microphone before starting; a refusal fails the session with `DictationException.MicrophoneDenied`, whose `describe(context)` says what to do.
- **Animated text.** `CanvistView` turns on the editor's animations unless the system's animations are off, and repaints on every display refresh only while a frame is animating, so drafts breathe, final text fades in, and kinetic text moves on Android.

The library now depends on `kotlinx-coroutines-android` and OkHttp 4. The sample app has a mic button that dictates through a relay when built with one, or with the device's recognizer, and the dictation guide (`docs/src/guides/dictation.md`) covers the Android API.

#### Dictate into the iOS editor

_Packages:_ 🟠 _canvist_ffi_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #231](https://github.com/canvist/canvist/pull/231)

The `Canvist` Swift package can now turn speech into text at the caret. The words still being said show faint, rewrite themselves as the speech model revises them, and settle into ink once final. Drafts never enter the document.

- **`CanvistDictation`** dictates into a `CanvistView`, with an observable `state` (`idle`, `connecting`, `listening`, `finishing`, `failed`) for SwiftUI and UIKit buttons. `stop()` lets the last words become final; `cancel()` drops them. A session that fails or ends leaves no draft behind.
- **`RelayDictationSource`** streams the microphone as 16 kHz PCM16 to canvist's dictation relay over a WebSocket, authorized with a token your server mints.
- **Calls and headsets.** An audio interruption (a call, Siri, another app) finishes the session as `stop()` does, so the words already said become final. A route or engine configuration change moves capture to the new microphone and keeps the session, or finishes it cleanly when capture can't restart.
- **`OnDeviceDictationSource`** uses Apple's `SpeechAnalyzer` on iOS 26 and newer, for offline use and apps without a relay. It has no polish pass.
- **Animated text.** `CanvistView` turns on the editor's animations unless Reduce Motion is on, and repaints on a display link only while a frame is animating, so drafts breathe, final text fades in, and kinetic text moves on iOS.

`canvist_ffi` decodes the relay's messages for the native bindings: `Editor.receiveDictation(message)` applies a relay message and returns a `DictationEvent`, `dictationStartMessage(language, polish)` opens a session with the text before the caret as context, and `dictationStopMessage()` ends one.

The example app has a mic button in its toolbar, and the dictation guide (`docs/src/guides/dictation.md`) covers running the relay, minting tokens, and the Apple API.

#### A native rich-text editor for iOS

_Packages:_ 🟠 _canvist_ffi_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #171](https://github.com/canvist/canvist/pull/171)

The `Canvist` Swift package now ships `CanvistView`, a native UIKit editor, and `CanvistEditor` to show it in SwiftUI.

- **Native text input.** Typing, input methods with marked text, autocorrect, and dictation go through `UITextInput`; the system draws the caret, selection handles, and loupe, and shows the edit menu, with a Format menu for the registered extensions. Hardware keyboard shortcuts run the editor's key bindings, and undo works with the system's gestures.
- **Platform text.** The document is measured with CoreText and painted with Core Graphics, follows Dark Mode and Dynamic Type, scrolls documents of any length, and keeps the caret above the keyboard.
- **VoiceOver** reads the document line by line, with a headings rotor.
- **Task checkboxes** toggle with a tap.
- The example app is a real editor with a toolbar of typed commands, and two editors collaborating over Yjs.

#### The full editor engine for iOS and Android

_Packages:_ 🟠 _canvist_ffi_, 🟠 _canvist_headless_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #157](https://github.com/canvist/canvist/pull/157)

`canvist_ffi`, the native binding behind the `Canvist` Swift package and the `canvist-android` Kotlin library, now runs the real editor instead of a placeholder string. An `Editor` owns a document with the StarterKit's commands, lays it out with `canvist_layout`, and hands the platform a display list to paint.

- **Typed commands in Swift and Kotlin.** Generated handles (`kit.bold.toggleBold()`, `kit.heading.toggleHeading(level: 2)`) build commands checked against the same metadata as Rust, TypeScript, and Dart. Queries decode to typed values.
- **Platform text.** `CoreTextMeasurer` and `PaintMeasurer` measure with each platform's own text engine, so lines wrap where UIKit and Android would wrap them.
- **Platform text input.** The document is exposed the way `UITextInput` and `InputConnection` address text, with marked text for IME composition, autocorrect replacements, and the geometry for carets, selection handles, and candidate windows.
- **Accessibility.** Blocks with their roles (headings, list items, quotes, code) and visual lines, for VoiceOver and TalkBack.
- **Collaboration.** Editors are Yjs peers, through updates or the y-sync protocol.

`canvist_headless` gains `Doc::can_undo` and `Doc::can_redo`, which answer from the shared history on a collaborative document.

#### Add the native build pipeline for iOS, Android and Flutter

_Packages:_ 🟠 _canvist_ffi_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #87](https://github.com/canvist/canvist/pull/87)

- New `canvist_ffi` crate exports a placeholder `EditorHandle` (`new`, `insert_text`, `text`, `version`) through UniFFI. It is backed by a plain `String` until the editor engine replaces it.
- `platforms/apple`: `CanvistFFI.xcframework` (device + simulator arm64), generated Swift bindings in a `Canvist` Swift package, a SwiftUI sample app, and XCTest/XCUITest suites that run on an iOS Simulator.
- `platforms/android`: cargo-ndk builds for `arm64-v8a` and `x86_64`, generated Kotlin bindings in a `:canvist` Android library, a Compose sample app, and instrumented tests that run on an emulator.
- `platforms/flutter`: a `canvist_flutter` Dart package that binds the handle through flutter_rust_bridge v2 and builds Rust with Dart native-assets build hooks, plus an example app whose `integration_test` runs on both simulators.
- New devenv scripts `build:ios`, `build:android`, `test:ios`, `test:android` and `test:flutter`, a path-gated `native` CI workflow, and a native toolchain guide in the docs.

#### Add CanvistEditor, a rich-text editor widget painted from the Rust layout

_Packages:_ 🟠 _canvist_flutter_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #167](https://github.com/canvist/canvist/pull/167)

`canvist_flutter` is now an editor, not just the engine:

- `CanvistEditor` paints canvist's Rust layout with a `DisplayPainter`, measured by `ParagraphMeasurer` with Flutter's own text engine, so lines wrap where Flutter draws them. Only the viewport is laid out, and shaped text runs are cached.
- Input:
  - Text arrives through a delta-model `TextInputClient` that edits the block holding the caret. That covers IME composition, autocorrect, and dictation, and Backspace and Enter from soft keyboards join and split blocks.
  - Hardware keys run the extensions' key bindings.
  - Touch devices get selection handles and the adaptive toolbar.
  - Mouse and trackpad support drag, double click, triple click, shift-click, and a right-click menu.
  - Copy and paste keep formatting within the editor.
- Undo and redo, scrolling that keeps the caret in view, accessibility semantics (text field value, selection, and actions), dark mode, and text scaling. Assistive technology and UI automation that set the field's whole text get the smallest edit, so formatting survives.
- `CanvistController` holds the document and runs typed commands and queries from the engine's handles. It applies Yjs updates and y-sync messages, notifying listeners on every change. `CanvistController.keyPlatform` makes `Mod` Cmd on Apple devices.
- `CanvistStyle` and `CanvistFonts` choose fonts, size, and line height.
- The example app is a full editor with a formatting toolbar and a two-peer collaboration demo.
- Tests:
  - Widget tests cover text input, IME, keys, mouse and touch selection, the toolbar, scrolling, semantics, collaboration, and fast typing.
  - Golden tests compare the editor's layout and pixels with server rendering, both from the painter and from the live widget.
  - Integration tests run on the iOS Simulator and an Android emulator.
  - Patrol tests drive the example app through the device: the platform keyboard, native taps and swipes, long presses, the toolbar, two peers, and system dark mode. They also compare the editor's on-device pixels with server rendering.
  - Keystroke-to-frame budgets run on the host and on devices.

#### Export speed, counted instead of timed

_Packages:_ 🟠 _canvist_headless_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #196](https://github.com/canvist/canvist/pull/196)

The `bench / speed` check's headless export benchmarks now compare callgrind instruction counts instead of wall time. Their wall time on the Linux x86_64 runner measured where the linker placed the export hot loop: because the workspace links with LTO and one codegen unit, any code change could shift that loop to an address where the same instructions run slower, and which side won depended on the runner's CPU. Pull requests that never touched the export path moved the number between −26% and +35%, which is why its threshold had climbed to 40%.

Measured, not guessed: on one runner the divan binaries showed a revision 7% faster while a second build of the same sources showed it 13% slower, and callgrind counted the same instructions (within 0.2%) either way. The new `counts` bench suite, run under valgrind through gungraun (iai-callgrind's new name), reports exact counts that the same binary reproduces on every machine, so the `headless/export/*` threshold is gone and the 10% default applies. Wall time still gates every other suite, and the export budgets in the performance guide still bound wall time absolutely.

#### Record every commit for hosts that lay a document out

_Packages:_ 🟠 _canvist_headless_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #152](https://github.com/canvist/canvist/pull/152)

With the new `journal` feature, `Doc::record_commits` turns on a journal of every commit that changes the document: local calls, collaborators' updates, the shared undo history, and the repairs collaboration makes. `Doc::take_commits` drains it. A host keeping a layout applies each commit, so changes made outside its own `Doc::edit` calls, such as commands other code runs or updates from peers, still reach the layout.

`Renderer::display_list` returns the display list `Renderer::svg` paints, so native hosts can compare their own rendering with server rendering.

- **Return the commits a y-sync message applied.** `Doc::receive_sync_changes` handles a y-sync message as `receive_sync` does and also returns the commit of every update that changed the document, so interactive hosts lay out only what changed. _Packages:_ 🟠 _canvist_headless_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #161](https://github.com/canvist/canvist/pull/161)

#### Add `canvist_layout`, the layout engine

_Packages:_ 🟠 _canvist_layout_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #192](https://github.com/canvist/canvist/pull/192)

- Data-driven `Theme` rules for blocks, marks, and embeds, with a default matching TipTap's StarterKit.
- A batched `TextMeasurer` trait with a per-(font, segment) cache, a deterministic `FixedMeasurer`, and a `ParleyMeasurer` behind the `parley` feature.
- UAX #14 line breaking with CSS `pre-wrap` semantics, UAX #9 bidi, tabs, embeds, and hard breaks.
- `DocumentLayout` with container blocks, list markers, viewport virtualization with estimated heights, and scroll anchoring.
- Incremental relayout from a `Commit`. A keystroke re-breaks only the lines around the edit, even in a 100 KB paragraph, and a structural edit re-flattens only the root subtrees it touched.
- Hit testing, caret and selection rectangles, selection bounds for anchoring host UI, and a `LayoutNavigator` for vertical caret motion that implements `canvist_core::LineNavigator` behind the `editor` feature.
- A `DisplayList` with dirty-rectangle damage, plus `to_svg` and `to_html` renderers whose CSS reproduces the canvas line breaks.
- Release-mode performance budget tests and `divan` benchmarks at 100, 10k, and 100k blocks, plus long and heavily formatted paragraphs.

#### Measure with system fonts, and resync a layout without its commits

_Packages:_ 🟠 _canvist_layout_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #161](https://github.com/canvist/canvist/pull/161)

- `ParleyMeasurer::with_system_fonts` reads the fonts installed on the machine, for desktop hosts. Registered fonts add families without standing in for the generic ones.
- `DocumentLayout::resync` brings a layout up to date with a document it missed commits for, keeping measurements and the layouts of unchanged blocks.

#### Add `canvist_model`, the block-based document model

_Packages:_ 🟠 _canvist_model_

- `Schema` built from block, mark, and embed specs that extensions contribute.
- `Document` with stable `BlockId`s, nested containers, and `InlineText` that stores formatting as mark runs and embeds as single characters.
- Invertible `Step`s with point mapping. `Transaction` applies them atomically with rollback, and `Commit` records which blocks changed for incremental layout.
- ProseMirror/TipTap-compatible JSON import and export.
- Property tests for invariants and exact undo, a 20,000-keystroke typing stress test, and `divan` benchmarks covering 100 to 100,000 blocks.

- **Share the HTML link URL policy.** Expose is_safe_link_url for browser-facing document serializers, allowing HTTP, HTTPS, mailto, and relative references. _Packages:_ 🟠 _canvist_model_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #218](https://github.com/canvist/canvist/pull/218)

#### Paint any display list, and shape with the system's fonts

_Packages:_ 🟠 _canvist_paint_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #161](https://github.com/canvist/canvist/pull/161)

- `paint_display_list` paints a `canvist_layout` display list through any `Painter`, with a `DisplayStyle` transform and optional fill. Canvas text frames now paint through it too, and `GREEK_PIXELS` moves with it.
- `Shaper::with_system_fonts` reads the fonts installed on the machine, for desktop hosts.
- `ShapedRun` gains `coords`, `embolden`, and `skew`, with `embolden_amount()` and `shear()`.

#### Add `canvist_scene`, the canvas's document model

_Packages:_ 🟠 _canvist_scene_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #128](https://github.com/canvist/canvist/pull/128)

`canvist_scene` models a canvas as a tree of typed nodes (pages, frames, groups, rectangles, ellipses, polygons and stars, vector paths, booleans, images, text frames, components, and instances), each with typed properties, ordered by fractional keys.

- Every change is one of five invertible steps (`InsertNodes`, `RemoveNodes`, `Move`, `SetProp`, `Text`), grouped in transactions that roll back on drop and invert exactly for undo.
- A text frame holds a full `canvist_model` document, so the text editor works inside it.
- Scenes read and write JSON in a canonical flat form and in a nested form, with optional ids and keys, that people and agents write.

### 📝 Changed

- **Keep descriptions out of the generated extension descriptors.** The descriptors in `@canvist/headless/extensions` no longer carry each command, query, and field's `doc` as data: it is a comment above each entry in the generated file. Types never read it, and as data it shipped in every browser bundle (627 bytes gzipped of `@canvist/web`). `doc` is now optional on `CommandSpec`, `QuerySpec`, and `FieldSpec`, and `engine.metadata()` is typed as `ExtensionDescriptor[]`, with every description, for tools such as agent tool schemas that need them. _Packages:_ 🟠 _@canvist/headless_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #156](https://github.com/canvist/canvist/pull/156)
- **Encode and decode client-side protocol messages by hand.** `RelayMessage::from_json` now reads a `serde_json::Value` instead of going through the derived decoder for internally tagged enums, and `ClientMessage::to_json` writes its text directly. Native clients that decode relay messages carry 33 KiB less code; tests hold both to the derived forms, byte for byte. `ClientMessage::to_json` returns a `String`, since it can no longer fail. _Packages:_ 🟠 _canvist_dictation_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #231](https://github.com/canvist/canvist/pull/231)

### 🐛 Fixed

- **Publish `@canvist/canvas` to npm.** `@canvist/canvas`, the design canvas for the browser, now publishes to npm with the rest of the SDK, through npm trusted publishing. _Packages:_ 🟢 _@canvist/canvas_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #202](https://github.com/canvist/canvist/pull/202)
- **Read the bundled WebAssembly module from a file path.** `load()` converts the bundled module's `file:` URL to a path before reading it, so the package type-checks under JSR's `deno publish` as well as with `@types/node`. _Packages:_ 🟢 _@canvist/headless_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #125](https://github.com/canvist/canvist/pull/125)
- **Move the repository to canvist/canvist.** canvist now lives at [github.com/canvist/canvist](https://github.com/canvist/canvist). Every repository, documentation, and badge link points there, the npm packages declare their repository, homepage, and issue tracker (with support@canvist.dev), and the release workflows run for the `canvist` organisation. The website footer has a Contact link to support@canvist.dev. _Packages:_ 🟢 _@canvist/headless_, 🟢 _@canvist/react_, 🟢 _@canvist/vue_, 🟢 _@canvist/web_, 🟢 _canvist_canvas_, 🟢 _canvist_canvas_wasm_, 🟢 _canvist_collab_, 🟢 _canvist_core_, 🟢 _canvist_extensions_, 🟢 _canvist_ffi_, 🟢 _canvist_layout_, 🟢 _canvist_model_, 🟢 _canvist_paint_, 🟢 _canvist_scene_, 🟢 _canvist_web_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #148](https://github.com/canvist/canvist/pull/148)

#### Screen readers meet the text field first, and placeholders have 4.5:1 contrast

_Packages:_ 🟢 _@canvist/web_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #168](https://github.com/canvist/canvist/pull/168)

- In Firefox and Safari, where text arrives through a hidden textarea, the textarea now sits right after the canvas, as EditContext's field does in Chromium, so screen readers reach the editor's text field before its document mirror.
- The placeholder shows the body text's colour at 62% instead of 50%, which gives 4.5:1 contrast on the StarterKit's light and dark pages.
- New browser tests: an axe audit (WCAG 2.2 AA) of editable, read-only, empty, and menu-showing editors; virtual screen reader smoke tests; and Safari composition, Android keyboard, and touch input sequences in Chromium, Firefox, and WebKit.

#### Keep `@canvist/web` lean when it compiles only the StarterKit

_Packages:_ 🟢 _@canvist/web_, 🟢 _canvist_core_, 🟢 _canvist_extensions_, 🟢 _canvist_layout_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #179](https://github.com/canvist/canvist/pull/179)

`@canvist/web` compiles the StarterKit alone. It now carries no code for extensions its schema cannot reach:

- Clipboard codecs and StarterKit theme rules for extension blocks and marks compile only with their features.
- Table grids, ink drawings, and kinetic motion compile only with `canvist_layout`'s `tables`, `ink`, and `kinetic` features. Layout's hot paths read a row's grid part through accessors that are always `None` without `tables`.
- The editor builds its extension metadata the first time it is read, not on every build. The browser editor never reads it.

Across the extension layers, its bundle budget in `tools/bench/size.json` moves from 350,000 to 359,000 gzipped bytes, and its wasm budget from 340,000 to 345,000, for engine growth every host shares:

- JSON object and list values in attributes and command arguments.
- List and record argument types.
- The clipboard core's new block and mark handling.
- Extensions vetoing updates, `can()` dry runs, and editor settings.
- Text alignment and direction in layout.

#### Publish the Dart and Flutter packages to pub.dev

_Packages:_ 🟢 _canvist-dart_, 🟢 _canvist_flutter_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #150](https://github.com/canvist/canvist/pull/150)

The `canvist` package's Rust crate no longer inherits anything from the Cargo workspace. It names `canvist_headless` by the exact crates.io release it was generated against, which monochange bumps on every release, and the workspace's `[patch.crates-io]` builds the local sources inside this repository. So the build hook compiles the crate from the pub cache, where the workspace does not exist.

Both packages now ship a `LICENSE`, a `README.md`, and a repository link, and allow `flutter_rust_bridge` patch releases. CI validates both archives with `pub publish --dry-run` and builds and tests the `canvist` archive outside the repository. The release workflow publishes them after crates.io.

#### Fix three ways collaborating peers' documents could diverge

_Packages:_ 🟢 _canvist_collab_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #135](https://github.com/canvist/canvist/pull/135)

- A block copy that loses its id to a concurrently moved copy is now evicted from where it sits in the shared array, not from its old place in the model. Blocks inserted after it in the same update used to land out of order on the receiving peer.
- A hidden copy of a block, such as one inside a list that no longer allows it, no longer claims the block's id when reading a document from scratch. `Binding::document` used to hide the shown copy and delete it from the shared document.
- `Reorder::take_ready` is replaced by `Reorder::take_next`, which releases one update at a time against the document's current state vector. An update that yrs keeps pending, because it is inserted next to another client's item that has not arrived, no longer lets that client's later updates overtake it. The binding and canvist Sync rooms both apply updates this way.

- **Prevent CSS injection in exported HTML.** Validate alignment, highlight colors, and text-style values when exporting HTML, including values imported from JSON or collaboration. Unsupported CSS expressions, escapes, comments, and declaration delimiters are omitted while text and valid styles are preserved. Supported styles include simple alignment keywords, hex and named colors, flat color functions, quoted or unquoted font family lists, and nonnegative sizes in supported units. _Packages:_ 🟢 _canvist_extensions_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #220](https://github.com/canvist/canvist/pull/220)
- **Reject executable link schemes in HTML exports.** Clipboard and headless HTML export omit href for links with unsupported schemes while preserving text and formatting. Both HTML serializers use the same navigation policy and continue escaping allowed attribute values. _Packages:_ 🟢 _canvist_extensions_, 🟢 _canvist_headless_, 🟢 _canvist_layout_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #218](https://github.com/canvist/canvist/pull/218)
- **Stop restarting Android keyboards while the editor has focus.** Android keyboards mark the word at the caret when their input starts, for suggestions. `CanvistEditor` sent its own state back without that mark, which made Android restart the keyboard, which marked the word again, several times a second for as long as the editor had focus. The keyboard and its suggestion strip churned, and suggestions and autocorrect kept resetting. The editor now leaves the word the keyboard marks alone, and composing over it works as before. _Packages:_ 🟢 _canvist_flutter_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #187](https://github.com/canvist/canvist/pull/187)
- **Keep a selection the app sets while the keyboard is still starting.** A keyboard's first updates after the editor gains focus describe the caret the editor opened with. When an app set a new selection in that moment, for example selecting everything as the editor opens, those late updates arrived after it and collapsed the selection, so the next format applied to nothing. `CanvistEditor` now recognises an update that only returns to a selection it has since replaced, and keeps its own. _Packages:_ 🟢 _canvist_flutter_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #195](https://github.com/canvist/canvist/pull/195)
- **Draw bold and italic text at the weight and slant layout measured.** The GPU and CPU painters drew every glyph from a font's default instance, so bold text in a variable font (such as the system UI font) painted at regular weight, and fonts without a bold or italic face drew neither. Glyph runs now carry the variation coordinates parley shaped with, and synthetic bold and italic when the font lacks them. _Packages:_ 🟢 _canvist_paint_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #161](https://github.com/canvist/canvist/pull/161)

<details>
<summary><strong>📖 Documentation</strong></summary>

#### Rewrite the docs for people and agents using canvist

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #130](https://github.com/canvist/canvist/pull/130)

- New structure: get started (one quick start per platform, each marked available, preview, or coming soon), core concepts, an extension catalogue, a build-your-own-editor guide, guides, an AI agent guide, canvist Cloud, and reference.
- Every Rust, TypeScript, and Dart sample runs in CI: Rust pages are doc tests of `canvist_book`, and `docs/check-snippets.ts` type-checks, analyzes, and runs the others, checking printed output against the comments.
- The website serves `/llms.txt` and `/llms-full.txt`, and groups the docs sidebar by `SUMMARY.md` parts. A draft `canvist` agent skill lives in `skills/canvist/`.
- Design records, research, the roadmap, and canvist Cloud operations move to `docs/internal/`, outside the published docs.

#### Document React Native and Lynx, and list them as previews

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #199](https://github.com/canvist/canvist/pull/199)

- New quick starts for [React Native](docs/src/quick-start/react-native.md) and [Lynx](docs/src/quick-start/lynx.md): install from the repository, show an editor, add a toolbar that follows the selection, save and load, and what calls from JavaScript cost.
- The platform tables in the README and the quick-start index, the website's platforms section, and the agent notes in `/llms.txt` list React Native and Lynx as previews, installed from GitHub.
- The agent guide and the `canvist` skill list React Native and Lynx, and the skill the iOS, Android, and desktop editors, among the packages that exist.

- **Mark the browser platforms Available.** The web, React, Vue, server-side rendering, and design canvas quick starts, the platform tables in the readme and the docs, the agent guide and skill, and the website's platform list now say "Available". The package readmes describe read-only editors, placeholders, menus, collaboration, server rendering, and the bundle budget. _Packages:_ ⚪ _@canvist/canvas_, ⚪ _@canvist/react_, ⚪ _@canvist/vue_, ⚪ _@canvist/web_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #173](https://github.com/canvist/canvist/pull/173)

</details>

<details>
<summary><strong>⚡ Performance</strong></summary>

- **Drop metadata descriptions from the browser editor's module.** `@canvist/web` builds its WebAssembly module with `--cfg canvist_omit_docs`, which leaves the command, query, and argument descriptions out of `canvist_core`'s metadata. Only bindings that generate types read them, and the browser module never does. With `wasm-opt --converge`, the editor ships 349.1 KB gzipped, down from 349.97 KB, under its 350 KB budget. _Packages:_ ⚪ _@canvist/web_, ⚪ _canvist_core_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #154](https://github.com/canvist/canvist/pull/154)

</details>

<details>
<summary><strong>🔒 Security</strong></summary>

#### Bound nesting in Markdown and HTML imports

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #222](https://github.com/canvist/canvist/pull/222)

Markdown blocks, inline syntax, and embedded HTML now share a maximum of 32 active parser levels. HTML containers and marks consume the same budget before nested trees are built, bounding recursive normalization and disposal. This prevents deeply nested imported or pasted markup from exhausting the native or WebAssembly stack.

`clipboard::try_from_html` and `clipboard::try_from_markdown` return `NestingLimitExceeded` without returning partial content. Headless conversion, import, and paste, web HTML paste and drop, and native HTML/Markdown paste propagate a normal `parse` error before editing the document. The existing infallible Rust readers preserve over-limit input as literal plain text.

- **Bound parent ancestry work when loading scene JSON.** Resolve parent depths once with an iterative traversal, preserving stable depth ordering and deterministic cycle errors for flat parent chains. _Packages:_ ⚪ _canvist_scene_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #219](https://github.com/canvist/canvist/pull/219)

</details>

<details>
<summary><strong>🧪 Testing</strong></summary>

#### Test canvas and server-rendered HTML for pixel parity in every browser

_Packages:_ ⚪ _@canvist/web_, ⚪ _canvist_layout_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #138](https://github.com/canvist/canvist/pull/138)

- Playwright renders a fixture matrix (system and web fonts, a variable font, CJK with `unicode-range` subsets, Arabic and Hebrew, Devanagari, three emoji formats, letter spacing, sizes from 10 to 64 px) as the canvas, the SSR HTML, and SVG, at device pixel ratios 1 to 3, fractional zoom, and light and dark themes, in Chromium, Firefox, and WebKit on macOS and Linux.
- Line boxes, runs, and caret stops are compared exactly; pixels with pixelmatch and SSIM against per-browser limits, with every known difference documented. Each run uploads a side-by-side report.
- A Rust test holds `parley`, with the same Inter file, to Chromium's line breaks.

</details>
