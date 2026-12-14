---
"@canvist/ssr": perf
"rust:canvist_canvas": perf
"rust:canvist_canvas_wasm": perf
"rust:canvist_desktop": perf
"rust:canvist_ffi": perf
"rust:canvist_headless": perf
"rust:canvist_headless_wasm": perf
"rust:canvist_layout": perf
"rust:canvist_paint": perf
---

# Cut SSR/scene/canvas WASM sizes, add `@canvist/ssr/html`, and speed up FFI/mobile hosts

Adds a lightweight `@canvist/ssr/html` entrypoint that omits `parley` and the bundled TTF (~3.4x smaller WASM for HTML-only SSR), deduplicates the bundled Atkinson Hyperlegible font via a single static slice and zero-copy `Blob` registration, trims unused `canvist_layout` extension features from starter-kit canvas/SSR builds, upgrades `canvist_ffi`'s `TextIndex` to an incremental chunked Fenwick tree, adds unchanged-frame and caret-blink fast paths in `canvist_ffi`, strips iOS static libraries in `platforms/apple/build.sh`, and optimizes CoreText and Android measurement and clip culling.

## What changed

- **Lightweight `@canvist/ssr/html` entrypoint (`canvist_headless`, `canvist_headless_wasm`, `@canvist/ssr`):** Added `ssr-html` feature omitting `parley` and the bundled font (`@canvist/ssr/html` WASM: 451.6 KB raw / 179.2 KB gz vs 1.48 MB raw / 597.1 KB gz full — 70% smaller, 3.3x reduction), exported `@canvist/ssr/html` (`createHtmlRenderer`, `HtmlRenderer`, `loadHtmlRenderer`) with 100% test coverage.
- **Bundled font deduplication & unused feature trimming (`canvist_paint`, `canvist_layout`, `canvist_canvas`, `canvist_canvas_wasm`, `canvist_headless`, `canvist_desktop`):** Added `canvist_paint::bundled_font()` backed by a single `static` byte slice and `ParleyMeasurer::register_static_font` (zero-copy `Blob`, eliminating the duplicate 54 KB TTF copy in `@canvist/scene`), and gated `canvist_layout/{ink,kinetic,tables,theme-extensions}` on `canvist_headless/extras` (`@canvist/ssr wasm`: -15.6 KB gz; `@canvist/scene wasm`: -41.2 KB gz; `@canvist/canvas wasm`: -42.1 KB gz).
- **Incremental `TextIndex` & fast frames (`canvist_ffi`):** Upgraded `TextIndex` to a chunked slab + Fenwick tree (`CHUNK_TARGET = 16`, `CHUNK_MAX = 32`) with incremental `Split`, `Join`, `InsertBlocks`, and `RemoveBlocks` handling, deduplicated collapsed-caret offset lookups in `Session::selection`, and added `PaintedState` fast paths skipping `DisplayList` rebuilds on unchanged frames (4.2 us -> 68.9 ns, 61x) and caret-blink toggles (~1.5 us). Added `enter_and_join` and `caret_blink` benchmarks and registered `canvist_ffi/keystroke` in `tools/bench/speed.json`.
- **Apple & Android hosts (`platforms/apple`, `platforms/android`):** Added `strip -x` for iOS static libraries in `platforms/apple/build.sh`, an `O(N)` `CTRunGetAdvances` fast path in `CoreTextMeasurer.swift`, zero-allocation `isRtl` + reusable scratch buffers in `PaintMeasurer.kt`, and clip-bounds item culling in `DisplayPainter.kt` / `CanvistView.kt`.
- **Tightened budgets (`tools/bench/size.json`):** Added `@canvist/ssr html wasm` / `@canvist/ssr html JS` tracking and tightened stale gzip/raw budgets for `@canvist/ssr`, `@canvist/scene`, `@canvist/canvas`, and `libcanvist_ffi`.
