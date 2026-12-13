---
"rust:canvist_layout": perf
"rust:canvist_scene": perf
"rust:canvist_canvas": perf
"rust:canvist_canvas_wasm": perf
"rust:canvist_paint": perf
"rust:canvist_desktop": perf
"rust:canvist_dictation": perf
"rust:canvist_extensions": perf
"rust:canvist_ffi": perf
"rust:canvist_headless": perf
---

# Faster layout, scene, canvas, paint, desktop and a 34% smaller FFI library

Eliminates hot-path allocations and quadratic scans across layout, scene, canvas, paint, desktop, and headless crates, and adds a size-optimized `ffi-release` profile for native libraries.

## What changed

- **Layout:** `O(N)` `apply_override`, LTR bidi skip, `row_slots` free-list, zero-alloc `DisplayList::damage`, `line_grapheme_metrics`, and flt2dec-free float formatting (-27% display list, -40% arrow keystroke).
- **Scene & canvas:** static empty `Arc`s, single-lookup `set_prop`, `insert_records_direct` (-62% bulk insert, -44% `from_json` chains), `Outline::Rect`, `paint_order`, in-place transform drag, and incremental text layout (-45–52% hit-testing).
- **Paint & desktop:** rect fast paths (-68% SVG export, -56% walk, -38% raster), boxed cached `CpuPainter`, and `O(G)` accessibility tree (-74%).
- **Native FFI & build tooling:** added `[profile.ffi-release]` (`opt-level = "s"`, `panic = "abort"`, `strip = "debuginfo"` + post-bindgen strip), reducing `libcanvist_ffi` by 33.8% gzipped (3.31 MB → 2.05 MB raw), removed duplicate bundled font registration, and updated Apple/Android/bench build scripts.
