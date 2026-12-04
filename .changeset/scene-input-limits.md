---
"rust:canvist_scene": fix
"rust:canvist_canvas": fix
"rust:canvist_collab": fix
---

# Bound what untrusted scene input can ask for

- Added `canvist_scene::MAX_SCENE_DEPTH` (128 levels). Scene JSON, `InsertNodes` steps, and moves now refuse a parent chain deeper than it, so a malformed or hostile scene file can no longer walk the index build and paint recursion off the call stack. Collaborative updates go through the same step validation.
- Added `canvist_scene::MAX_POLYGON_POINTS` (4096). A polygon shape with more points than that is refused by the existing out-of-range property validation, wherever it comes from, and `canvist_canvas`'s polygon geometry clamps the corner count and saturates a star's doubled corner count, so a caller that bypasses validation cannot overflow the count or grow one path past the limit.
