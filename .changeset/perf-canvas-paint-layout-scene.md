---
"rust:canvist_canvas": perf
"rust:canvist_canvas_wasm": perf
"rust:canvist_desktop": perf
"rust:canvist_headless": perf
"rust:canvist_headless_wasm": perf
"rust:canvist_layout": perf
"rust:canvist_paint": perf
"rust:canvist_scene": perf
---

# Speed up canvas painting, R-tree culling, scene JSON, layout runs, and desktop frames

Removes quadratic index updates and post-edit paint-order cliffs on large scenes, adds R-tree zoomed-in viewport culling in `canvist_paint`, replaces `BezPath::to_svg` + `new Path2D` in Canvas2D with native rect/rounded-rect primitives and state caching, streams `Scene::to_json_string` without intermediate `serde_json::Value` trees, coalesces contiguous display-list text runs and decorations, and removes full-pixmap clones and display-list rebuilds on desktop caret blinks.

## What changed

- **Canvas2D painter (`canvist_canvas_wasm`):** Implemented `Painter::{fill_rect, stroke_rect, fill_rounded_rect, stroke_rounded_rect, push_layer_rect}` and shadow drawing with native `fillRect`, `strokeRect`, `rect`, and `roundRect` (with `BezPath` fallback), added a `Canvas2dState` stack across `save`/`restore`/`reset` to skip redundant JS context property writes, and formatted hex colours on the stack (`format_hex_rgba`).
- **Scene index & hit testing (`canvist_canvas`):** Replaced the `O(N^2)` parent-only batch check in `SceneIndex::changed` with linear-time deduping (`bulk_apply_insert`: 1.09 ms at 1k, 17.7 ms at 10k), added lazy `OnceLock<FxHashMap<NodeId, u32>>` paint-order caching (`PaintOrder`) so large scenes keep `O(1)` rank lookup after edits (`marquee_after_insert/10000`: 61.5 us, matching fresh `marquee/10000` at 61.4 us), and skipped rank lookup in `hit::topmost` when at most one candidate hits.
- **Viewport culling (`canvist_paint`):** Added zoomed-in R-tree culling (`walk_rtree`) in `paint_page` when a page has >= 256 children and the visible viewport covers less than half of the page extent, sorting only visible top-level subtrees by `SceneIndex::paint_order` (`walk_zoomed_in/10000`: 65.1 us vs 4.21 ms full walk, 65x faster).
- **Streaming scene JSON (`canvist_scene`, `canvist_headless`, `canvist_headless_wasm`, `canvist_canvas_wasm`):** Added `Scene::to_json_string` writing directly to a pre-sized `String` in exact canonical alphabetical key order without building `serde_json::Value`/`BTreeMap` trees (`to_json_string/1000`: 485 us vs 3.71 ms `to_json`, 7.6x faster; `/10000`: 8.74 ms vs 80.4 ms, 9.2x faster), wired into `SceneDoc::to_json_string`, `WasmSceneDoc::to_json`, and `CanvasApp::scene_json`.
- **Display-list run & decoration coalescing (`canvist_layout`):** Coalesced contiguous same-style plain LTR text pieces before `Arc::clone` (guarding justified soft lines so widened space advances stay intact) and merged contiguous identical decorations (`display_list_viewport`: 8.16 us -> 6.51 us, -20.2%; starter-kit SVG output 8,166 B -> 5,845 B, -28.4%).
- **Desktop editor (`canvist_desktop`):** Removed the ~10 MB `Pixmap::clone` on every `render_rgba8`/`render_png` call (`render_png`: 15.43 ms -> 14.03 ms median) and reused the cached `DisplayList` on caret-blink-only ticks via `sync_caret_item` (`caret_blink_frame/10000`: 397 ns).
- **Benchmarks & tests:** Added `canvas/marquee_after_insert`, `canvas/bulk_apply_insert`, `paint/walk_zoomed_in`, `scene/to_json_string`, and `desktop/caret_blink_frame` benchmarks plus parity tests for lazy paint order, zoomed-in R-tree culling, and byte-exact `to_json_string`.
