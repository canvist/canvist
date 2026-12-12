All notable changes to this project will be documented in this file. This changelog is managed by [monochange](https://github.com/monochange/monochange).

## [0.3.1](https://github.com/canvist/canvist/releases/tag/v0.3.1) (2026-12-12)

### Changed

- **No package-specific changes were recorded; `@canvist/canvas` was updated to 0.3.1 as part of group `sdk`.**

## [0.3.0](https://github.com/canvist/canvist/releases/tag/v0.3.0) (2026-12-09)

### 🐛 Fixed

#### Replace vello_cpu Canvas2D fallback in `@canvist/canvas` with direct Canvas2D painting

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #292](https://github.com/canvist/canvist/pull/292)

- Implemented `Canvas2dPainter` directly on `web_sys::CanvasRenderingContext2d` for the non-WebGPU fallback in `canvist_canvas_wasm`, removing the `canvist_paint/cpu` (`vello_cpu` + `fearless_simd` + `vello_common` + `glifo`) dependency from `@canvist/canvas` while keeping the `webgpu` backend and `"cpu"` fallback API contract intact.
- Switched `@canvist/canvas` (`package.json`, `deno.json`, and `tools/bench/size.json`) to `--profile wasm-web --no-opt` and `tools/wasm/optimize-wasm.ts` (`binaryen@132`).
- Added target-specialized `canvist_scene::sort` (delegating to `std` on native and a compact comparator-erased heapsort on `wasm32`) and switched `canvist_scene` and `canvist_canvas` sort sites to eliminate `driftsort`/`quicksort` monomorphizations in both `@canvist/canvas` and `@canvist/scene`.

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

### 📝 Changed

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

- **Load the WebAssembly module again after a failed load.** `mountCanvas` kept the promise of its first module load even when that load failed, so one dropped download made every later `mountCanvas` reject until the page reloaded. A failed load is now forgotten, and the next mount fetches the module again. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #269](https://github.com/canvist/canvist/pull/269)

## [0.2.1](https://github.com/canvist/canvist/releases/tag/v0.2.1) (2026-11-07)

### Changed

- **No package-specific changes were recorded; `@canvist/canvas` was updated to 0.2.1 as part of group `sdk`.**

## [0.2.0](https://github.com/canvist/canvist/releases/tag/v0.2.0) (2026-11-04)

### 🚀 Feature

#### Package `@canvist/canvas` for npm, starting from your own scene

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #170](https://github.com/canvist/canvist/pull/170)

`@canvist/canvas` is now an npm package like the other browser packages: a `package.json` with `repository`, `files`, and `exports`, a TypeScript build into `dist/`, and a tarball the release workflow checks. It is versioned with the SDK, and publishes once its npm name is bootstrapped and its trusted publisher set up.

- `mountCanvas(canvas, { scene })` starts from scene JSON, nested or flat, instead of always the demo scene. It defaults to one empty page; `demo: true` keeps the demo. Peers that start from the same scene share the same state, so merging them duplicates nothing.
- The handle gains `toJson()`, `encodeState()`, and `applyUpdate(update)`, to store a scene, start another canvas from it, and merge stored state.
- `canvist_canvas_wasm`: `App::with_scene(client, &scene)` and `App::encode_state()`, and `CanvasApp.create` takes the starting scene. `SceneJson` is re-exported from `@canvist/headless/scene`.
- `@canvist/headless`: `Registered`, `StarterKit`, and `Content` are now declared in its wasm-free type module, so a package that only needs the scene types (such as `@canvist/canvas`) type-checks without the WebAssembly built. Every entry point still exports them.

### 🐛 Fixed

- **Publish `@canvist/canvas` to npm.** `@canvist/canvas`, the design canvas for the browser, now publishes to npm with the rest of the SDK, through npm trusted publishing. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #202](https://github.com/canvist/canvist/pull/202)

<details>
<summary><strong>📖 Documentation</strong></summary>

- **Mark the browser platforms Available.** The web, React, Vue, server-side rendering, and design canvas quick starts, the platform tables in the readme and the docs, the agent guide and skill, and the website's platform list now say "Available". The package readmes describe read-only editors, placeholders, menus, collaboration, server rendering, and the bundle budget. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #173](https://github.com/canvist/canvist/pull/173)

</details>
