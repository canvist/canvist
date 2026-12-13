---
"rust:canvist_model": perf
"rust:canvist_core": perf
"rust:canvist_crdt": perf
"rust:canvist_collab": perf
"rust:canvist_extension_clipboard": perf
"rust:canvist_extension_hashtag": perf
---

# Faster document editing, CRDT sync, and streaming Markdown/HTML/JSON exports

Removes allocations and quadratic work from the core editing, CRDT, collaboration, and clipboard export paths.

## What changed

- **Streaming exports:** Markdown export is about 78% faster, HTML about 49%, and JSON about 24% by streaming directly instead of building intermediate trees.
- **Core & model:** inline `TouchedBlocks`, `blocks_between` range traversal, cached `after_updaters`, `Vec`-backed savepoints, inline capture slots in `mini_regex`, and ASCII fast paths.
- **CRDT & collab:** `Vec`-backed `Value::Map` and `FastProps`, boxed `Value::Transform`, zero-copy snapshot decoding, raw-byte `merge_deltas` splicing, and `O(N)` reconcile skipping unchanged blocks.
