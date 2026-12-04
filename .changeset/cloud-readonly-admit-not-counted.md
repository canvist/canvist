---
"rust:canvist_cloud": fix
---

# Do not count unwritten documents opened by read-only sync sessions

`App::admit` now takes the session's `Scope` and leaves monthly active document usage untouched when a read-only session opens a document name that is not active this month and has no stored state; admission checks the store with a byte-free existence lookup. Upgrading an already-open Hocuspocus document from read-only to write scope now re-runs admission with write scope before upgrading the session. Rooms that have never held content and have no peers are unloaded on the next flush pass instead of waiting out the idle eviction, and reading an unwritten name over REST answers 404.
