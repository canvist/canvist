---
"rust:canvist_crdt": feat
---

# Introduce `canvist_crdt`, the native CRDT engine for documents and canvas scenes

Add `crates/canvist_crdt`, a `#![forbid(unsafe_code)]`, purpose-built CRDT core unifying document blocks and canvas scene nodes with Kleppmann's commutative movable tree, integer-prefix base-256 fractional indexing, UTF-8 native B+ tree FugueMax text with lossless `SplitMarker` slices and inline embeds, Peritext rich-text marks (including overlapping marks), unboxed scene property values, GC-safe compensating collaborative undo, deterministic columnar snapshots with on-demand lazy hydration, decode limits, and a scalable `canvist-sync` v1 wire protocol and dirty-delta awareness.
