---
"rust:canvist_cloud": fix
---

# Keep in-flight persistence from restoring a deleted document

`DELETE /v1/documents/{*name}` now waits for any in-flight flush or idle eviction on the document's room, marks the room closed while holding its persistence lock through the store deletion, and prevents closed rooms from flushing, persisting, or compacting afterwards.
