All notable changes to this project will be documented in this file. This changelog is managed by [monochange](https://github.com/monochange/monochange).

## [0.3.1](https://github.com/canvist/canvist/releases/tag/v0.3.1) (2026-12-14)

<details>
<summary><strong>⚡ Performance</strong></summary>

#### Fix base-36 `BlockId` JSON and eliminate core/extension scale traps and WASM leaks

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #319](https://github.com/canvist/canvist/pull/319)

Fixes a `BlockId` base-10 serialization bug in `Document::to_json_string`, eliminates quadratic and full-document scale bottlenecks across `canvist_core` and extensions, and strips accidental `zmij`, `ipnsort`, `driftsort`, and Unicode debug-table leaks from WebAssembly builds.

##### What changed

- **Base-36 `BlockId` serialization fix:** `Document::to_json_string` now writes `BlockId` in base 36 via a stack-buffered formatter shared with `BlockId::Display`, matching `Document::to_json` and `BlockId::from_str`.
- **Core & regex speedups:** `structure::delete_range` now batches contiguous covered sibling ranges per tree level (O(depth + removed) instead of O(N^2)), `commands::marks_at` uses single-pass `InlineText::marks_around`, `is_mark_active` avoids allocation at collapsed carets, and `mini_regex` tracks required-byte multiplicity and a secondary literal byte so input rules reject non-matching trigger characters before spawning the PikeVM.
- **Extension scale fixes:** `Details::after_update` repairs only touched/inserted details blocks instead of scanning all blocks on every structural edit; `MarkdownReveal` checks boundaries without allocating all-runs vectors; `CharacterCount` adds ASCII fast paths and early-exit limit checks; `ClearFormatting` removes only present mark kinds and skips top-level lifts; `FindAndReplace` hoists pattern compilation, adds exact/ASCII fast paths, and binary-searches navigation steps.
- **WASM size & binding cleanups:** `clipboard::html_write` serializes ink strokes via `canvist_model::write_value_json` (removing `serde_json`/`zmij` from `/full`), `display`/`emoji`/`hashtag` use `canvist_model::sort_compact_by` on `wasm32`, `canvist_web` removes `{other:?}` debug formatting, and `canvist_headless_wasm` streams `snapshot()`, serializes `query_value()` directly, and fast-paths empty/`null` arguments.

</details>

## [0.3.0](https://github.com/canvist/canvist/releases/tag/v0.3.0) (2026-12-09)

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
