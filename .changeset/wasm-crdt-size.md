---
"rust:canvist_crdt": patch
"rust:canvist_collab": patch
"rust:canvist_headless": patch
"@canvist/collab": patch
"@canvist/web": patch
---

# Shrink CRDT and collaboration WASM footprint without sacrificing native speed

- Added target-specialized `canvist_crdt::sort` (delegating to `std` on native and a type-erased in-place heapsort on `wasm32`) and compact `wasm32` backends for `TextStream::op_index` and `MovableTree::children` while preserving full `BTreeMap`/`BTreeSet` asymptotics on native targets.
- Replaced `TreeNode::named_props`, `LazySnapshot::stream_ranges`, `BlockMap` split-tail maps, snapshot active-peer sets, and `BTreeMap::from_iter` calls with sorted vectors and direct inserts, boxed `RunKind::Embed` attributes, and replaced `to_lowercase()` in ASCII history key matching with `eq_ignore_ascii_case`.
- Reduced `canvist_headless_wasm` (`collab`) by 62.0 KiB raw (-20.6 KiB gzip) and `canvist_web` (`collab`) by 58.2 KiB raw (-18.0 KiB gzip) on stable Rust with zero public API changes.
