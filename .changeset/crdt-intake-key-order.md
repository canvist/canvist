---
"rust:canvist_crdt": fix
---

# Make snapshot and named property intake independent of key order

Snapshot decoding for the stream directory and node named properties now collects entries first, sorts once by key with original position as tie-breaker, and keeps the last entry for each repeated key instead of inserting into a sorted vector one entry at a time. On native targets, `TreeNode::named_props` uses a `BTreeMap`-backed `NamedProps` collection (keeping the sorted vector on `wasm32`) so property intake does not depend on key order.
