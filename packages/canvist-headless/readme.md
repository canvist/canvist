<p align="center">
  <a href="https://github.com/canvist/canvist">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/vector/lockup-dark.svg">
      <img width="220" src="https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/vector/lockup.svg" alt="canvist" />
    </picture>
  </a>
</p>

<p align="center">
  <a href="https://github.com/canvist/canvist/blob/main/docs/src/quick-start/server-typescript.md"><strong>Quick start</strong></a> ·
  <a href="https://github.com/canvist/canvist/blob/main/docs/src/readme.md"><strong>Docs</strong></a> ·
  <a href="https://github.com/canvist/canvist/blob/main/docs/src/reference/contributing.md"><strong>Contributing</strong></a> ·
  <a href="https://github.com/canvist/canvist"><strong>canvist</strong></a>
</p>

<p align="center">
  <a href="https://www.npmjs.com/package/@canvist/headless"><img src="https://img.shields.io/npm/v/%40canvist%2Fheadless?color=3B2CF5" alt="npm version" /></a>
  <a href="https://github.com/canvist/canvist/actions/workflows/ci.yml"><img src="https://github.com/canvist/canvist/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status" /></a>
  <a href="https://unlicense.org"><img src="https://img.shields.io/badge/license-Unlicense-3B2CF5" alt="Unlicense" /></a>
</p>

# @canvist/headless

canvist's document model and editing engine for JavaScript with no DOM: Node, Deno, Bun, and Workers. Convert between ProseMirror/TipTap JSON, HTML, Markdown, and text, and run typed editing commands, with the same Rust core the editor uses, compiled to WebAssembly.

Its types, classes, and extension descriptors come from [`@canvist/core`](../canvist-core), which loads no WebAssembly; this package adds the module that runs them.

```sh
npm install @canvist/headless
```

```ts
import { createEngine } from "@canvist/headless";

const engine = await createEngine(); // TipTap's StarterKit
const doc = engine.parse("markdown", "Hello world");

doc.select({ path: [0], offset: 6 }, { path: [0], offset: 11 });
doc.commands.toggleBold();
doc.export("html"); // "<p>Hello <strong>world</strong></p>"
```

## Types follow your extensions

A document only offers the commands, queries, blocks, and marks of the extensions you registered:

```ts
import { bold, createEngine, heading } from "@canvist/headless";

const engine = await createEngine([bold, heading]);
const doc = engine.create();

doc.commands.setHeading({ level: 2 }); // levels are 1 | 2 | 3 | 4 | 5 | 6
doc.commands.toggleItalic(); // type error: italic is not registered
doc.commands.setHeading({ level: 7 }); // type error
```

## Every other extension

`@canvist/headless` compiles in TipTap's StarterKit. Every other extension canvist ships, from highlights and text styles to mentions, emoji, and media, is in `@canvist/headless/full`: a larger WebAssembly module with the same API.

```ts
import { createEngine, highlight, starterKit } from "@canvist/headless/full";

const engine = await createEngine([...starterKit, highlight]);
const doc = engine.parse("markdown", "Hello world");
doc.selectAll();
doc.commands.toggleHighlight();
doc.export("html"); // "<p><mark>Hello world</mark></p>"
```

## What else it does

- **Positions:** `{ path, offset }`, where `path` walks the block tree and `offset` counts UTF-16 code units, like JavaScript strings. Errors are `CanvistError`s with the same stable `code`s as the Rust and Dart packages.
- **Workers:** runtimes without a file system pass the module they imported: `createEngine(undefined, { wasm })`, with `wasm` from `@canvist/headless/wasm/canvist_headless_wasm_bg.wasm`.

A typed command costs about 0.7 µs in Node, at 10,000 paragraphs. `node bench/overhead.ts` reproduces the numbers.

## Other packages

This package leaves out what most servers don't need, so its StarterKit module is about 267 KB gzipped. Each of these has its own module:

- **Collaboration:** [`@canvist/collab`](../canvist-collab) has the same API, and its documents are native `canvist_crdt` peers and `canvist-sync` v1 server endpoints (`share`, `syncStart`, `receiveSync`). The 0.2.2 release on npm still uses Yjs and y-websocket's protocol; native sync ships in the next release. Its [`examples/server`](../canvist-collab/examples/server) serves `POST /convert` and a `/sync/:room` WebSocket in a few lines.
- **Server-side rendering:** [`@canvist/ssr`](../canvist-ssr) renders a document as HTML and CSS laid out exactly as `@canvist/web` paints it, so the live editor hydrates from it without moving a pixel, and as SVG for previews. See [Server-side rendering](../../docs/src/quick-start/ssr.md).
- **Canvas scenes:** [`@canvist/scene`](../canvist-scene) loads canvist canvas scenes and exports SVG and PNG, for thumbnails, social cards, and designs an agent writes.

<details>
<summary><strong>Development</strong></summary>

```sh
(cd ../canvist-core && npm ci && npm run build)   # the package this one builds on
npm ci
npm run build:wasm      # the StarterKit module into wasm/, and the full one into wasm-full/
npm test                # conformance and API tests in Node
deno task test          # the same, in Deno
npm run check:types     # tsc --noEmit, including the type-level tests
npm run build           # JavaScript and declarations for npm, into dist/
```

The extension descriptors are generated in `@canvist/core` (`npm run generate` there). The tests run the shared fixtures in [`conformance/`](../../conformance), which the Rust and Dart packages run too.

</details>
