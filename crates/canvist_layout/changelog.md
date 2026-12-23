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

#### Fix base-36 `BlockId` JSON and eliminate core/extension scale traps and WASM leaks

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #319](https://github.com/canvist/canvist/pull/319)

Fixes a `BlockId` base-10 serialization bug in `Document::to_json_string`, eliminates quadratic and full-document scale bottlenecks across `canvist_core` and extensions, and strips accidental `zmij`, `ipnsort`, `driftsort`, and Unicode debug-table leaks from WebAssembly builds.

##### What changed

- **Base-36 `BlockId` serialization fix:** `Document::to_json_string` now writes `BlockId` in base 36 via a stack-buffered formatter shared with `BlockId::Display`, matching `Document::to_json` and `BlockId::from_str`.
- **Core & regex speedups:** `structure::delete_range` now batches contiguous covered sibling ranges per tree level (O(depth + removed) instead of O(N^2)), `commands::marks_at` uses single-pass `InlineText::marks_around`, `is_mark_active` avoids allocation at collapsed carets, and `mini_regex` tracks required-byte multiplicity and a secondary literal byte so input rules reject non-matching trigger characters before spawning the PikeVM.
- **Extension scale fixes:** `Details::after_update` repairs only touched/inserted details blocks instead of scanning all blocks on every structural edit; `MarkdownReveal` checks boundaries without allocating all-runs vectors; `CharacterCount` adds ASCII fast paths and early-exit limit checks; `ClearFormatting` removes only present mark kinds and skips top-level lifts; `FindAndReplace` hoists pattern compilation, adds exact/ASCII fast paths, and binary-searches navigation steps.
- **WASM size & binding cleanups:** `clipboard::html_write` serializes ink strokes via `canvist_model::write_value_json` (removing `serde_json`/`zmij` from `/full`), `display`/`emoji`/`hashtag` use `canvist_model::sort_compact_by` on `wasm32`, `canvist_web` removes `{other:?}` debug formatting, and `canvist_headless_wasm` streams `snapshot()`, serializes `query_value()` directly, and fast-paths empty/`null` arguments.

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

### 📝 Changed

#### Paint the StarterKit dark theme on canvist's violet Ink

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

- **Bound the grid a table's spans can make.** `TableMap::new` sized a table's dense grid from its row and column spans alone, so spans read from imported content could ask for a grid far larger than the table holding them. The grid now shares a fixed budget of slots, the new public `MAX_TABLE_SLOTS`, over the table's rows, and no row grows past its share: a cell crossing the row's last column is cut short there, the way a cell already is by one spanning down into its slot from above, and a cell past it leaves the grid. Tables whose grid fits the budget are built exactly as before, and a table with more rows than the budget still builds a grid one column wide. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #300](https://github.com/canvist/canvist/pull/300)

#### Unify gzip-optimal WASM build pipeline and gate unused module exports

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #291](https://github.com/canvist/canvist/pull/291)

- Added shared `tools/wasm/optimize-wasm.ts` running `binaryen@132` `wasm-opt -O3` with inlining disabled (`--*-inline-max-function-size=0`, `--low-memory-unused`, `--zero-filled-memory`, `--converge` on `<2.5 MiB` modules, `--enable-simd` when requested), replacing the package-local script in `@canvist/web`.
- Switched `@canvist/headless`, `@canvist/collab`, `@canvist/ssr`, and `@canvist/scene` to `--profile wasm-web --no-opt` with `RUSTFLAGS="--cfg canvist_omit_docs"` (plus `-C target-feature=+simd128` for `@canvist/scene` so `vello_cpu`/`fearless_simd` emits hardware SIMD128 instead of a 1.2 MiB scalar fallback).
- Gated `WasmEngine` and `WasmDoc` in `canvist_headless_wasm` behind the default `document` feature so `@canvist/ssr` (`--no-default-features --features ssr`) and `@canvist/scene` (`--no-default-features --features scene`) only link the classes they export.
- Replaced `BTreeSet<u32>` in `canvist_layout`'s `visible_spans` with a sorted `Vec<u32>`, eliminating a `BTreeSet<u32>` monomorphization across all layout WASM modules.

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

#### Adornments: text an extension shows without it being part of the document

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #250](https://github.com/canvist/canvist/pull/250)

`Extension::adornments` returns text to show at points in the document, and `Editor::adornments` collects it after every update. `DocumentLayout::set_adornments` lays it out: each adornment sits between the two carets at its point (upstream before it, downstream after it), is drawn faint in its block's style, and never changes document offsets, so hit testing, line edges, and vertical motion stay in document terms. The browser editor passes them to layout after every change.

`Editor::select_with_affinity` sets the selection with the caret on one side of its point, and the browser editor uses it for clicks, so a click keeps the end of a wrapped line, or the side of an adornment, it landed on. A change that alters neither the document nor the selection, such as storing marks for the next character, now keeps the caret's affinity instead of resetting it.

### 🐛 Fixed

#### Write the table spans the grid was built with to HTML

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #267](https://github.com/canvist/canvist/pull/267)

Server-rendered HTML wrote a cell's `colspan` and `rowspan` as the document held them, while the table's grid clamped them. A cell whose JSON claimed a `colspan` of `4294967295` was laid out across 1,000 columns but exported with the full number. The HTML now carries the clamped spans: at most 1,000 columns and 65,534 rows, the limits browsers apply.

`canvist_model` exports those limits as `MAX_COLSPAN` and `MAX_ROWSPAN`, and the table extension and the HTML reader use them in place of their own copies.

- **Lay out blocks with absurdly large heights.** Layout sums block heights in 1/64 px integers. A height from a document attribute, such as an image's `height`, can be any finite number, and one of `1e30` converted to `i64::MAX` units, so adding the next block's offset overflowed: a panic in debug builds and negative positions in release. Positions and heights now convert to at most 2^31 px, which keeps every sum in range, as browsers saturate their layout units. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #262](https://github.com/canvist/canvist/pull/262)
- **Number ordered lists that start near the ends of the integer range.** An ordered list's `start` attribute can hold any 64-bit integer. Layout added each item's index to it and the HTML renderer subtracted one from it, so a list starting at `9223372036854775807` panicked in debug builds, and in release numbered its second item `-9223372036854775808.`. Both now stop at the ends of the range. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #262](https://github.com/canvist/canvist/pull/262)
- **Clamp table colspans to 1,000 columns.** `TableMap` sized a table's grid by every cell's `colspan`, however large. A document whose cell claimed a colspan of `9223372036854775807`, as any JSON can, made layout panic with a capacity overflow, and one of a billion columns tried to allocate gigabytes. A colspan over 1,000 is now clamped to 1,000, as browsers clamp the HTML attribute, so table layout and the table commands see the same grid a browser would. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #262](https://github.com/canvist/canvist/pull/262)

<details>
<summary><strong>⚡ Performance</strong></summary>

#### Lay out long words without rescanning them for every grapheme

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #262](https://github.com/canvist/canvist/pull/262)

A word with no break opportunity, such as a long URL or a pasted token, wraps by being cut between graphemes. Each cut found every grapheme boundary from the cut to the end of the word and measured every grapheme by summing advances from the start of the word, so a 40,000-character word took most of a second to lay out. Cuts now measure only the graphemes they take, and a span inside a word counts the characters before it instead of decoding them.

Relaying out a paragraph that is one 2,000-character word after a keystroke takes 0.12 ms instead of 3.1 ms, one 10,000-character word 1.1 ms instead of 57 ms, and one 40,000-character word 14 ms instead of 0.93 s. Lines break exactly where they did.

</details>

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

#### Add `canvist_layout`, the layout engine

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

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #161](https://github.com/canvist/canvist/pull/161)

- `ParleyMeasurer::with_system_fonts` reads the fonts installed on the machine, for desktop hosts. Registered fonts add families without standing in for the generic ones.
- `DocumentLayout::resync` brings a layout up to date with a document it missed commits for, keeping measurements and the layouts of unchanged blocks.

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

#### Fit the web editor in its 350 KB budget

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #137](https://github.com/canvist/canvist/pull/137)

- `@canvist/web` now ships 349.8 KB gzipped, measured as an app bundles it (`npm run size`, enforced in CI). The WebAssembly module is optimized without inlining, which gzips smaller.
- `canvist_layout::css_number` formats CSS numbers without `core`'s float formatting, which no longer links into the module.
- `EditorState::change` and `InputRule::new` keep one copy of their logic instead of one per command and rule, and `Engine::metadata` is built on first use.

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
- **Move the repository to canvist/canvist.** canvist now lives at [github.com/canvist/canvist](https://github.com/canvist/canvist). Every repository, documentation, and badge link points there, the npm packages declare their repository, homepage, and issue tracker (with support@canvist.dev), and the release workflows run for the `canvist` organisation. The website footer has a Contact link to support@canvist.dev. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #148](https://github.com/canvist/canvist/pull/148)

#### Keep `@canvist/web` lean when it compiles only the StarterKit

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

<details>
<summary><strong>🧪 Testing</strong></summary>

#### Test canvas and server-rendered HTML for pixel parity in every browser

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #138](https://github.com/canvist/canvist/pull/138)

- Playwright renders a fixture matrix (system and web fonts, a variable font, CJK with `unicode-range` subsets, Arabic and Hebrew, Devanagari, three emoji formats, letter spacing, sizes from 10 to 64 px) as the canvas, the SSR HTML, and SVG, at device pixel ratios 1 to 3, fractional zoom, and light and dark themes, in Chromium, Firefox, and WebKit on macOS and Linux.
- Line boxes, runs, and caret stops are compared exactly; pixels with pixelmatch and SSIM against per-browser limits, with every known difference documented. Each run uploads a side-by-side report.
- A Rust test holds `parley`, with the same Inter file, to Chromium's line breaks.

</details>
