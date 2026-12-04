---
"rust:canvist_crdt": fix
---

# Enforce a remote clock ceiling in `canvist_crdt`

Refuse remote delta operations and snapshots whose logical clock or clock span reaches or exceeds `REMOTE_CLOCK_CEILING` before mutating document state, and widen `Run::contains_op` range checks to `u64` so runs at the top of the clock range cannot become invisible to `find_op`.
