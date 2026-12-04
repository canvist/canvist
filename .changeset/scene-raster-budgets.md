---
"rust:canvist_paint": fix
"rust:canvist_headless": fix
---

# Bound the raster sizes untrusted scene input can cause

- `CpuPainter::new` and `CpuPainter::reset` now refuse a raster of more than `MAX_RASTER_PIXELS` (33,554,432 pixels, 128 MiB as RGBA8) or a side beyond what `vello_cpu` renders (65,408 wide, 65,532 tall), returning `CpuError::TooLarge` instead of allocating an unbounded pixmap or panicking inside the rasteriser; `SceneDoc::export_png` surfaces the refusal as a `render` error.
- `SceneDoc::add_image` now counts an image's bytes with checked arithmetic and refuses a zero side, a side beyond the rasteriser's 16-bit image format, or a byte count beyond the raster budget's memory as `invalidArgs`; `Assets::insert_rgba8` keeps its documented panic with a checked length check, so a wrapping byte count can never store an image.
