---
"rust:canvist_crdt": fix
---

# Make snapshot and property intake independent of key order

Snapshot decoding for the stream directory, node named properties, and node fast properties now collects entries first, sorts once by key with original position as tie-breaker, and keeps the last entry for each repeated key instead of inserting into a sorted vector one entry at a time or trusting wire order. On native targets, `TreeNode::named_props` and `TreeNode::fast_props` use `BTreeMap`-backed `NamedProps` and `FastProps` collections (keeping compact sorted vectors on `wasm32`) so property intake and lookups do not depend on key order.
