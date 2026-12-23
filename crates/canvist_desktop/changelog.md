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

- **No package-specific changes were recorded; `canvist_desktop` was updated to 0.2.2 as part of group `sdk`.**

## [0.2.1](https://github.com/canvist/canvist/releases/tag/v0.2.1) (2026-11-07)

### Changed

- **No package-specific changes were recorded; `canvist_desktop` was updated to 0.2.1 as part of group `sdk`.**

## [0.2.0](https://github.com/canvist/canvist/releases/tag/v0.2.0) (2026-11-04)

### 🚀 Feature

#### Add canvist_desktop, the editor for macOS, Windows, and Linux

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
