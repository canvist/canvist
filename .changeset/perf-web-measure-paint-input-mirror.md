---
"@canvist/web": perf
"rust:canvist_web": perf
---

# Speed up web text measurement, batched Canvas2D painting, scroll blitting, and DOM input

Replaces per-item `web-sys` Canvas2D bridge calls with a compact batched command buffer, drops the `web-sys` dependency from `canvist_web`, adds a pair-kerning fast path and targeted font eviction to `CanvasMeasurer`, caches incremental `AccessibilityMirror` DOM patches, coalesces pointer drag updates and layout reads in `InputBridge`, enables exact device-pixel scroll blitting, and strips duplicated JSDoc comments from generated `wasm-bindgen` JS glue.

## What changed

- **Batched Canvas2D command buffer & zero `web-sys` (`canvist_web`, `@canvist/web`):** Removed `web-sys` from `canvist_web`, encoded all paint ops into a flat 9-opcode typed stream with RGBA palette deduplication, and executed them in `CanvasPainter` with context state deduplication (`@canvist/web wasm`: 315.3 KB -> 313.3 KB gz, -4.2 KB raw / -2.0 KB gz; `@canvist/web collab wasm`: 385.8 KB -> 383.9 KB gz; `@canvist/web app bundle`: 330.3 KB -> 329.9 KB gz).
- **Exact device-pixel scroll blitting (`canvist_web`, `paint.ts`):** Added `Region::Scroll` + `OP_SCROLL_BLIT` so scroll-only frames copy unchanged pixels in device space and repaint only the newly exposed strip plus descender overhang.
- **Pair-kerning text measurement cache (`measure.ts`, `measure.rs`):** Added per-font ASCII single-char width tables and integer-keyed pair-kerning delta caches with full-segment verification and automatic contextual fallback, targeted `forget(families)` eviction, and ASCII UTF-16 length fast paths.
- **Incremental accessibility mirror (`mirror.ts`, `editor.ts`):** Skipped identical HTML updates and patched only changed top-level `.cv-doc` children using shared prefix/suffix diffing, removing redundant mirror scheduling on edits.
- **Zero-reflow input & pointer coalescing (`input.ts`, `input.rs`, `editor.ts`):** Merged version-gated `editContextState` skipping paragraph string copies when unchanged, returned the caret rect inside `frame()` to avoid an extra WASM round-trip, reused frame bounding boxes in `SyncContext`, positioned the hidden textarea with `translate3d`, and rAF-coalesced `pointermove` drags.
- **WASM JS glue trimming (`tools/wasm/optimize-wasm.ts`):** Stripped duplicated `/** ... */` JSDoc blocks from generated `wasm/*.js` while keeping `.d.ts` docs and `/* @ts-self-types */` pragmas intact (`@canvist/web collab JS`: 12.4 KB -> 8.0 KB gz, -35.3%; `@canvist/headless JS`: 10.0 KB -> 9.3 KB gz, -6.5%).
- **Budgets & tests (`tools/bench/size.json`, `packages/canvist-web/tests/perf.test.ts`):** Tightened gzip budgets for `@canvist/web` and `@canvist/headless` JS/WASM artifacts and added unit tests covering pair-kerning fallback, targeted font eviction, all 9 painter opcodes, scroll blitting, and incremental mirror patching.
