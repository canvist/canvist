---
"rust:canvist_crdt": fix
---

# Drop a `CrdtDoc`'s pending queue on demand

`CrdtDoc::discard_pending()` discards every operation still waiting in the causal pending queue without integrating it and returns how many were dropped. Document content, version vector, and undo history are untouched, and clients resend what was dropped on their next sync exchange.
