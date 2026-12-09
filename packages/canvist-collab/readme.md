<p align="center">
  <a href="https://github.com/canvist/canvist">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/vector/lockup-dark.svg">
      <img width="220" src="https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/vector/lockup.svg" alt="canvist" />
    </picture>
  </a>
</p>

<p align="center">
  <a href="https://github.com/canvist/canvist/blob/main/docs/src/guides/collaboration.md"><strong>Quick start</strong></a> ·
  <a href="https://github.com/canvist/canvist/blob/main/docs/src/readme.md"><strong>Docs</strong></a> ·
  <a href="https://github.com/canvist/canvist/blob/main/docs/src/reference/contributing.md"><strong>Contributing</strong></a> ·
  <a href="https://github.com/canvist/canvist"><strong>canvist</strong></a>
</p>

<p align="center">
  <a href="https://www.npmjs.com/package/@canvist/collab"><img src="https://img.shields.io/npm/v/%40canvist%2Fcollab?color=3B2CF5" alt="npm version" /></a>
  <a href="https://github.com/canvist/canvist/actions/workflows/ci.yml"><img src="https://github.com/canvist/canvist/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status" /></a>
  <a href="https://unlicense.org"><img src="https://img.shields.io/badge/license-Unlicense-3B2CF5" alt="Unlicense" /></a>
</p>

# @canvist/collab

canvist documents as native `canvist_crdt` peers, for Node, Deno, Bun, and Workers: join shared state, merge updates from other peers, and serve the `canvist-sync` v1 binary sync protocol, with the same typed commands as [`@canvist/headless`](../canvist-headless). Browser editors in the same room join with `@canvist/web/collab`.

> **Release status:** native `canvist_crdt` sync ships in the next release. `@canvist/collab` 0.2.2 on npm still makes Yjs peers (`fromYjs`) and serves `y-websocket`; this page describes `main` ([which release has native sync](../../docs/src/guides/collaboration.md#which-release-has-native-sync)).

```sh
npm install @canvist/collab
```

```ts
import { createEngine } from "@canvist/collab";

const engine = await createEngine();
using server = engine.parse("markdown", "Hello world");
server.share(1);
using peer = engine.fromState(server.encodeState(), 2);
peer.selectAll();
peer.commands.toggleBold();
peer.takeUpdates().forEach((update) => server.applyUpdate(update));
server.export("html"); // "<p><strong>Hello world</strong></p>"
```

`createEngine` returns a `CollabEngine`, whose documents are `CollabDoc`s: everything a `@canvist/headless` document does, plus these calls.

- **Peers:** `share(clientId)`, `encodeState()`, `stateVector()`, `encodeDiff(stateVector)`, `takeUpdates()`, and `applyUpdate(update)`. `engine.fromState(state, clientId)` joins from encoded state.
- **Sync server & clients:** `syncStart()` greets a connection, `receiveSync(message)` returns `{ reply, broadcast, changed }`, `flushSync()` sends the server's own changes, and `engine.joinMessage()` / `engine.joinSync(message, clientId)` join a room with no local state. [`examples/server`](./examples/server) serves `POST /convert` and a `/sync/:room` WebSocket in a few lines.
- **Checks:** `validate()` reports shared blocks the schema rejected, and updates still waiting for earlier causal dependencies.

Use `@canvist/headless` for documents that don't collaborate so you only ship the CRDT WebAssembly module where collaboration is needed. Run `node bench/overhead.ts` to measure local command and sync overhead.

## Every other extension

This module compiles in TipTap's StarterKit. Every other extension is in `@canvist/collab/full`, a larger module with the same API:

```ts
import { createEngine, highlight, starterKit } from "@canvist/collab/full";

const engine = await createEngine([...starterKit, highlight]);
using doc = engine.parse("markdown", "Hello world");
doc.share(1);
doc.selectAll();
doc.commands.toggleHighlight();
doc.takeUpdates(); // the change, for the other peers
```

## Workers

Runtimes without a file system pass the module they imported:

```ts
import { createEngine } from "@canvist/collab";
import wasm from "@canvist/collab/wasm/canvist_collab_bg.wasm";

const engine = await createEngine(undefined, { wasm });
```

See [Collaboration](../../docs/src/guides/collaboration.md) for rooms, sync servers, and canvist Cloud Sync.

<details>
<summary><strong>Development</strong></summary>

```sh
(cd ../canvist-core && npm ci && npm run build)   # the package this one builds on
npm ci
npm run build:wasm      # the StarterKit module into wasm/, and the full one into wasm-full/, with the collab feature
npm test                # conformance, API, and sync tests in Node
deno task test          # the same, plus the server example, in Deno
deno task server        # run the example server
npm run check:types     # tsc --noEmit
npm run build           # JavaScript and declarations for npm, into dist/
```

The tests run every case in the shared fixtures in [`conformance/`](../../conformance), the collaboration ones too.

</details>
