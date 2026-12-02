---
"@canvist/canvas": perf
"@canvist/core": perf
"@canvist/web": perf
"rust:canvist_canvas": perf
"rust:canvist_canvas_wasm": perf
"rust:canvist_cloud": perf
"rust:canvist_collab": perf
"rust:canvist_core": perf
"rust:canvist_desktop": perf
"rust:canvist_dictation_relay": perf
"rust:canvist_extension_clipboard": perf
"rust:canvist_extension_ink": perf
"rust:canvist_extension_list": perf
"rust:canvist_extension_markdown_reveal": perf
"rust:canvist_ffi": perf
"rust:canvist_headless": perf
"rust:canvist_headless_wasm": perf
"rust:canvist_layout": perf
"rust:canvist_model": perf
"rust:canvist_paint": perf
"rust:canvist_scene": perf
"rust:canvist_web": perf
website: perf
---

# Reduce latency, WASM bundle sizes, and bytes transferred across the workspace

- **Core, layout, collab, FFI, and scene latency:** eliminated per-keystroke allocations and full-document rescans across `canvist_model`, `canvist_core`, `canvist_layout`, `canvist_collab`, `canvist_ffi`, `canvist_headless`, `canvist_paint`, `canvist_canvas`, `canvist_scene`, and `canvist_desktop` (Fenwick-tree `TextIndex`, incremental wrap and scroll caches, pre-indexed keymaps, fast JSON/HTML/Markdown codecs, and compact PikeVM regex matching).
- **WASM bundle minimization:** replaced `core::fmt` float formatting/parsing tables, drift-sort monomorphizations, `serde_json/std`, and small hash maps across WASM crates with table-free helpers and compact arrays, switched `@canvist/canvas` to `--profile wasm-release` with `--cfg canvist_omit_docs`, and reduced `@canvist/web` WASM from 910 KB raw (356.8 KB gz / 282.7 KB br) to 783.8 KB raw (312.2 KB gz / 246.5 KB br) and the Vite app bundle from 371.0 KB gz to 326.8 KB gz.
- **Website and services:** pinned the Bricolage display font axis (`-23.7 KB` per page), removed the `/playground` boot waterfall (`-47.4%` editor-ready latency), and cut allocation and serialization overhead in `canvist_cloud` and `canvist_dictation_relay`.
- **PR regression gates:** re-enabled `bench / speed` and `bench / bundle size` on pull requests and tightened the WASM bundle budgets in `tools/bench/size.json` and `packages/canvist-web/package.json`.
