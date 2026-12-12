All notable changes to this project will be documented in this file. This changelog is managed by [monochange](https://github.com/monochange/monochange).

## [0.3.1](https://github.com/canvist/canvist/releases/tag/v0.3.1) (2026-12-12)

### Changed

- **No package-specific changes were recorded; `@canvist/scene` was updated to 0.3.1 as part of group `sdk`.**

## [0.3.0](https://github.com/canvist/canvist/releases/tag/v0.3.0) (2026-12-09)

### 🚀 Feature

#### Native CRDT ergonomics across Rust, WASM, TypeScript, Dart, Flutter, and UniFFI

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #284](https://github.com/canvist/canvist/pull/284)

Expose uniform, idiomatic native CRDT APIs across every downstream language binding after migrating off `yrs`:

- **Rust (`canvist`, `canvist_headless`, `canvist_ffi`):** re-export `canvist::crdt` behind the `collab` feature, add `SceneEngine::from_state` matching `Engine::from_state`, and update UniFFI (`canvist_ffi`) Swift/Kotlin bindings and docs for `canvist_crdt` and `canvist-sync` v1.
- **WASM & TypeScript (`@canvist/collab`, `@canvist/scene`, `@canvist/web`, `@canvist/core`):** add `fromState`, `joinMessage`, and `joinSync` on `CollabEngine`, add `fromState` on `SceneEngine` (keeping `fromYjs` as a deprecated alias), fix `@canvist/web`'s `randomClientId()` to guarantee non-zero `PeerId`s, and drop `yjs` / `y-protocols` / `y-websocket` / `lib0` devDependencies and test harnesses.
- **Dart & Flutter (`dart:canvist`, `canvist_flutter`):** add `Engine.fromState`, `Engine.joinMessage()`, and `Engine.joinSync()` matching Rust and TypeScript ergonomics, keeping `fromYjs` as a `@Deprecated` alias.
- **WASM32 cleanup (`canvist_crdt`):** box `RemovedInline::Embed`'s `Value` payload to shrink the enum and eliminate `variant-size-differences` on `wasm32-unknown-unknown`.

### 🐛 Fixed

#### Unify gzip-optimal WASM build pipeline and gate unused module exports

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #291](https://github.com/canvist/canvist/pull/291)

- Added shared `tools/wasm/optimize-wasm.ts` running `binaryen@132` `wasm-opt -O3` with inlining disabled (`--*-inline-max-function-size=0`, `--low-memory-unused`, `--zero-filled-memory`, `--converge` on `<2.5 MiB` modules, `--enable-simd` when requested), replacing the package-local script in `@canvist/web`.
- Switched `@canvist/headless`, `@canvist/collab`, `@canvist/ssr`, and `@canvist/scene` to `--profile wasm-web --no-opt` with `RUSTFLAGS="--cfg canvist_omit_docs"` (plus `-C target-feature=+simd128` for `@canvist/scene` so `vello_cpu`/`fearless_simd` emits hardware SIMD128 instead of a 1.2 MiB scalar fallback).
- Gated `WasmEngine` and `WasmDoc` in `canvist_headless_wasm` behind the default `document` feature so `@canvist/ssr` (`--no-default-features --features ssr`) and `@canvist/scene` (`--no-default-features --features scene`) only link the classes they export.
- Replaced `BTreeSet<u32>` in `canvist_layout`'s `visible_spans` with a sorted `Vec<u32>`, eliminating a `BTreeSet<u32>` monomorphization across all layout WASM modules.

#### Replace vello_cpu Canvas2D fallback in `@canvist/canvas` with direct Canvas2D painting

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #292](https://github.com/canvist/canvist/pull/292)

- Implemented `Canvas2dPainter` directly on `web_sys::CanvasRenderingContext2d` for the non-WebGPU fallback in `canvist_canvas_wasm`, removing the `canvist_paint/cpu` (`vello_cpu` + `fearless_simd` + `vello_common` + `glifo`) dependency from `@canvist/canvas` while keeping the `webgpu` backend and `"cpu"` fallback API contract intact.
- Switched `@canvist/canvas` (`package.json`, `deno.json`, and `tools/bench/size.json`) to `--profile wasm-web --no-opt` and `tools/wasm/optimize-wasm.ts` (`binaryen@132`).
- Added target-specialized `canvist_scene::sort` (delegating to `std` on native and a compact comparator-erased heapsort on `wasm32`) and switched `canvist_scene` and `canvist_canvas` sort sites to eliminate `driftsort`/`quicksort` monomorphizations in both `@canvist/canvas` and `@canvist/scene`.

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

- **A WebAssembly module that failed to load can load again.** Each package loaded its module once and kept the first promise, failure included. After a dropped connection, or a first call without the module a Worker has to pass, every later `createEngine`, `createEditor`, `createRenderer`, and `createSceneEngine` failed the same way until the page or process restarted. A failed load is now forgotten, so the next call tries again with its own source. `@canvist/core` has the shared `loadOnce` the packages use. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #263](https://github.com/canvist/canvist/pull/263)
