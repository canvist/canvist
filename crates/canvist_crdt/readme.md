# `canvist_crdt`

Purpose-built CRDT engine powering real-time collaboration for both `canvist` documents and canvas scenes.

## Highlights

- **Unified Kleppmann Movable Tree:** `O(log siblings)` inserts and zero-copy subtree moves with commutative cycle-breaking and integer-prefix base-256 fractional keys.
- **UTF-8 Native B+ Tree FugueMax Text:** Direct UTF-8 byte indexing (no UTF-16 conversion), maximal non-interleaving concurrency, `O(1)` sequential typing coalescing, and first-class inline embeds (`U+FFFC`).
- **Lossless Concurrent Split & Join:** First-class `SplitMarker` items preserve concurrent inserts, deletions, and marks across paragraph splits.
- **Native Peritext Rich-Text Marks:** Explicit expandability (`After`, `Before`, `Both`, `None`) and overlapping same-type marks (comments, tracked changes).
- **Unboxed Typed Values & GC-Safe Undo:** Zero JSON allocations on 60–120fps canvas drags and compensating per-peer undo that remains memory-safe with garbage collection enabled.
- **Deterministic Columnar Snapshots & Lazy Hydration:** Byte-identical canonical snapshots, on-demand stream hydration, state-vector diffing, shallow epoch compaction, and hardened wire decode budgets.
- **Scalable Protocol & Awareness:** Dense peer-table interning and dirty-delta awareness designed to scale past one million peers.
