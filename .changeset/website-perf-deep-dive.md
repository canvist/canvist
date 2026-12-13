---
app: user_change
---

# Load the landing page and playground faster

The website ships far less code: Rive is gone, the playground examples are precompiled, and the editor tooling loads only when it is needed.

## User impact

- **Landing page:** transfers 80% fewer bytes (371 → 72 KiB). The animated caret is now pure CSS, and first paint happens at about 190 ms instead of 360 ms.
- **Playground:** transfers 31% fewer bytes and runs 79% less script. The editor is ready in about 180 ms instead of 275 ms, and the code editor and compiler load on first use.
