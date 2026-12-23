All notable changes to this project will be documented in this file. This changelog is managed by [monochange](https://github.com/monochange/monochange).

## [0.3.1](https://github.com/canvist/canvist/releases/tag/v0.3.1) (2026-12-14)

<details>
<summary><strong>⚡ Performance</strong></summary>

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

### 🐛 Fixed

#### Unify gzip-optimal WASM build pipeline and gate unused module exports

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #291](https://github.com/canvist/canvist/pull/291)

- Added shared `tools/wasm/optimize-wasm.ts` running `binaryen@132` `wasm-opt -O3` with inlining disabled (`--*-inline-max-function-size=0`, `--low-memory-unused`, `--zero-filled-memory`, `--converge` on `<2.5 MiB` modules, `--enable-simd` when requested), replacing the package-local script in `@canvist/web`.
- Switched `@canvist/headless`, `@canvist/collab`, `@canvist/ssr`, and `@canvist/scene` to `--profile wasm-web --no-opt` with `RUSTFLAGS="--cfg canvist_omit_docs"` (plus `-C target-feature=+simd128` for `@canvist/scene` so `vello_cpu`/`fearless_simd` emits hardware SIMD128 instead of a 1.2 MiB scalar fallback).
- Gated `WasmEngine` and `WasmDoc` in `canvist_headless_wasm` behind the default `document` feature so `@canvist/ssr` (`--no-default-features --features ssr`) and `@canvist/scene` (`--no-default-features --features scene`) only link the classes they export.
- Replaced `BTreeSet<u32>` in `canvist_layout`'s `visible_spans` with a sorted `Vec<u32>`, eliminating a `BTreeSet<u32>` monomorphization across all layout WASM modules.

## [0.2.2](https://github.com/canvist/canvist/releases/tag/v0.2.2) (2026-11-25)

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

### 🐛 Fixed

#### Write the table spans the grid was built with to HTML

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #267](https://github.com/canvist/canvist/pull/267)

Server-rendered HTML wrote a cell's `colspan` and `rowspan` as the document held them, while the table's grid clamped them. A cell whose JSON claimed a `colspan` of `4294967295` was laid out across 1,000 columns but exported with the full number. The HTML now carries the clamped spans: at most 1,000 columns and 65,534 rows, the limits browsers apply.

`canvist_model` exports those limits as `MAX_COLSPAN` and `MAX_ROWSPAN`, and the table extension and the HTML reader use them in place of their own copies.

- **A WebAssembly module that failed to load can load again.** Each package loaded its module once and kept the first promise, failure included. After a dropped connection, or a first call without the module a Worker has to pass, every later `createEngine`, `createEditor`, `createRenderer`, and `createSceneEngine` failed the same way until the page or process restarted. A failed load is now forgotten, so the next call tries again with its own source. `@canvist/core` has the shared `loadOnce` the packages use. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #263](https://github.com/canvist/canvist/pull/263)
