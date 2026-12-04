---
"rust:canvist_crdt": fix
---

# Make snapshot and property intake independent of key order

Snapshot decoding for the stream directory, node named properties, and node fast properties now collects entries first, sorts once by key with original position as tie-breaker, and keeps the last entry for each repeated key instead of inserting into a sorted vector one entry at a time or trusting wire order. `TreeNode::named_props` and `TreeNode::fast_props` now use one `SortedProps` collection on every target: loads build it from the decoder's already-sorted vector with no allocation of its own, lookups stay logarithmic, and inserting fresh keys moves a bounded number of entries whatever order they arrive in.
