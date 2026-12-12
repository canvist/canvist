All notable changes to this project will be documented in this file. This changelog is managed by [monochange](https://github.com/monochange/monochange).

## [0.3.1](https://github.com/canvist/canvist/releases/tag/v0.3.1) (2026-12-12)

### Changed

- **No package-specific changes were recorded; `canvist_desktop` was updated to 0.3.1 as part of group `sdk`.**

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
