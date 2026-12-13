---
"rust:canvist_cloud": perf
"rust:canvist_dictation_relay": perf
---

# Faster cloud sync and dictation relay with distroless container images

Removes unnecessary allocations and blocking work from the cloud sync server and dictation relay, and switches both Docker images to distroless bases.

## What changed

- **Cloud sync:** zero-alloc validate scanner, `Bytes` zero-copy responses, `spawn_blocking` for heavy CRDT work, `RwLock` room state, shared `reqwest` client, lazy converter, typed analytics, and `cc-debian13:nonroot` distroless image.
- **Dictation relay:** shared `webpki-roots` TLS connector, lazy timers, reusable outbox buffer, typed provider wire decoding, and distroless image.
- **Cleanup:** deleted obsolete Yjs load/smoke test scripts and duplicate dev dependencies.
