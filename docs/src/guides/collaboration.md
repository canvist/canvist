# Collaboration

In this guide you make documents collaborative: put live editors in a room, share a document, merge edits from several people in any order, run a sync server, and use canvist Cloud instead of running one.

canvist documents use canvist's native CRDT engine (`canvist_crdt`) and binary `canvist-sync` v1 wire protocol underneath: FugueMax text sequences, Peritext rich-text marks, Notion-style `SplitMarker` lossless block splits, Kleppmann `MovableTree` atomic moves, and `O(changed_peers)` binary presence. Every Rust, Web, TypeScript, Dart, Flutter, Swift, and Kotlin peer speaks the same format.

## Which release has native sync

The native engine and `canvist-sync` v1 are on `main` and ship in the next release. Every 0.2.2 package on npm, crates.io, pub.dev, Maven Central and Swift Package Manager still syncs through Yjs (`yrs`) and `y-websocket`'s protocol. With 0.2.2:

- Peers share, join and exchange updates with the same calls as on this page, but the updates are Yjs updates, so 0.2.2 peers can't merge with peers built from `main`. JavaScript Yjs (`Y.Doc`) peers can join a 0.2.2 room.
- `connect` from `@canvist/web/collab` joins `y-websocket` servers, such as `y-websocket`'s own server or one built on 0.2.2's `receiveSync`.
- `fromState` is still called `fromYjs` (`from_yjs` in Rust), and `joinMessage` and `joinSync` don't exist yet.
- [canvist Cloud Sync](../cloud/sync.md) speaks `canvist-sync` v1 only, so a 0.2.2 client can't join it. To use it now, [build the packages from `main`](#use-the-next-release-before-it-ships).

### Use the next release before it ships

To try native sync before the release, build the npm packages from `main` and install them in your app from the tarballs. The build needs the Rust toolchain, `wasm-pack`, `binaryen` and Node; the repository's devenv shell installs them all.

```sh
git clone https://github.com/canvist/canvist
cd canvist
direnv allow .     # or: devenv shell

# Each `npm pack` runs the package's TypeScript build and writes a .tgz here.
cd packages/canvist-core
npm ci && npm pack
cd ../canvist-collab
npm ci && npm run build:wasm && npm pack
cd ../canvist-web
npm ci && npm run build:wasm && npm pack
```

Then, in your app, install the tarballs together, so `@canvist/web` uses the `@canvist/core` built beside it instead of 0.2.2 from npm:

```sh
npm install ../canvist/packages/canvist-core/canvist-core-*.tgz \
  ../canvist/packages/canvist-web/canvist-web-*.tgz
```

Add `../canvist/packages/canvist-collab/canvist-collab-*.tgz` for headless clients and servers. These builds carry `main`'s version number until the release bumps it, so reinstall from new tarballs after each pull.

## Put editors in a room

`@canvist/web/collab` connects a browser editor to any `canvist-sync` v1 server: the server below or [canvist Cloud Sync](../cloud/sync.md). The editor is the CRDT peer itself, so there is no external document object to keep in step:

```ts no_run
import { connect, createEditor } from "@canvist/web/collab";

const element = document.querySelector<HTMLElement>("#editor");

if (element !== null) {
	const editor = await createEditor(element, {
		placeholder: "Write together…",
	});
	const connection = connect(editor, {
		url: "wss://sync.example.com",
		room: "team-notes",
		params: { token: "…" },
	});

	connection.subscribe(() => console.log(connection.status, connection.synced));
	await connection.whenSynced();
}
```

- **`createEditor` from `@canvist/web/collab`** takes the same options as `@canvist/web`'s, and loads a second WebAssembly module with `canvist_crdt` inside. Editors that don't collaborate never download it.
- **The room's document replaces the editor's** once it arrives. An empty room gets one empty paragraph.
- **Undo is per person.** `Mod-z`, `editor.undo()`, and the `undo` command revert only this peer's changes, grouped by word as when typing alone.
- **It reconnects** with backoff when the connection drops, and catches up both ways. `connection.disconnect()` closes it for good. Call `connect` again to resume.
- **Every platform speaks the same state.** Read any room's state on a server with `engine.fromState(state, clientId)` from `@canvist/collab` (or Rust `Engine::from_state` / Dart `engine.fromState`).

### Show where everyone is

Other people's carets aren't part of the document, so they travel beside it: each peer sends its name, colour, and `editor.selection` whenever `editor.subscribe` fires, and draws everyone else's with `editor.caretRectAt(position)`. That's where a caret at `position` would be drawn in this editor, in document coordinates, or `null` when this peer's copy of the document doesn't have that position yet. `editor.toClientRect(rect)` converts it to viewport coordinates for an element over the editor.

[The collaboration example in the playground](/playground?example=collaboration) does this over a second WebSocket, with a server that passes each peer's position to the rest of the room.

## Share a document and merge edits

One peer, usually your server, creates the shared document. Others join from its state. Each peer needs its own **non-zero client id**, a positive integer no other peer uses.

In TypeScript, collaboration is in `@canvist/collab`. It has the same API as `@canvist/headless`, and its documents add the collaboration calls below. `@canvist/headless` leaves the CRDT engine out to keep its WebAssembly module minimal; use it for documents that don't collaborate. Every other extension is in `@canvist/collab/full`.

```sh
npm install @canvist/collab
```

```ts
import { createEngine } from "@canvist/collab";

const engine = await createEngine();

// The server owns the document and shares it first.
const server = engine.parse("markdown", "Attendees:");
server.share(1);
const state = server.encodeState();

// Two people join and type at the same moment.
const alice = engine.fromState(state, 2);
const bob = engine.fromState(state, 3);
alice.select({ path: [0], offset: 10 });
alice.insertText(" Alice");
bob.select({ path: [0], offset: 10 });
bob.insertText(" Bob");

// Updates can arrive in any order. Every peer ends up the same.
for (const update of [...bob.takeUpdates(), ...alice.takeUpdates()]) {
	server.applyUpdate(update);
}
console.log(server.export("text"));
// Attendees: Alice Bob
```

- `share(clientId)` turns an existing document into a shared one.
- `encodeState()` is the whole shared state as a compact `CVSN` binary snapshot, to store or send to a new peer.
- `fromState(state, clientId)` joins from encoded state.
- `takeUpdates()` returns the local edits made since the last call, as compact `CVDL` binary deltas.
- `applyUpdate(update)` merges a remote update or snapshot.

Have the server seed the document before anyone connects. A canvist document always has at least one block, so a peer that joins an empty shared document writes one, and two peers doing that at once end up with two.

## Run a sync server

`receiveSync` speaks the `canvist-sync` v1 binary protocol. Hand it each binary message from a connection, send `reply` back to that connection, and send `broadcast` to everyone else in the room. This is a complete Deno server:

```ts no_run
import { type CollabDoc, createEngine, type StarterKit } from "@canvist/collab";

const engine = await createEngine();
const rooms = new Map<
	string,
	{ doc: CollabDoc<StarterKit>; sockets: Set<WebSocket> }
>();

function room(name: string) {
	let found = rooms.get(name);
	if (found === undefined) {
		const doc = engine.parse("markdown", "# New document");
		doc.share(1);
		found = { doc, sockets: new Set() };
		rooms.set(name, found);
	}
	return found;
}

Deno.serve({ port: 8787 }, (request) => {
	const { socket, response } = Deno.upgradeWebSocket(request);
	const { doc, sockets } = room(new URL(request.url).pathname.slice(1));
	socket.binaryType = "arraybuffer";

	socket.onopen = () => {
		sockets.add(socket);
		socket.send(doc.syncStart());
	};
	socket.onmessage = (event) => {
		const { reply, broadcast } = doc.receiveSync(new Uint8Array(event.data));
		reply.forEach((message) => socket.send(message));
		for (const other of sockets) {
			if (other !== socket) broadcast.forEach((message) => other.send(message));
		}
	};
	socket.onclose = () => sockets.delete(socket);
	return response;
});
```

The server holds a real canvist document, so it can read, export, or transform the room at any time. After it runs commands itself, it sends the changes to everyone with `doc.flushSync()`.

To try it without deploying anything, open [the collaboration example in the playground](/playground?example=collaboration). It runs this server in your browser tab, with live editors connected to it, and shows the room's document on the server as people type.

The Rust (`receive_sync`) and Dart (`receiveSync`) packages have the same calls. The repository has complete servers for [TypeScript](https://github.com/canvist/canvist/tree/main/packages/canvist-collab/examples/server) and [Dart](https://github.com/canvist/canvist/blob/main/platforms/dart/example/server.dart).

## Connect headless clients

A headless client with no local state connects to a `canvist-sync` v1 room with `joinMessage()` and `joinSync()`:

```ts no_run
import { type CollabDoc, createEngine, type StarterKit } from "@canvist/collab";

const engine = await createEngine();
let doc: CollabDoc<StarterKit> | undefined;

const socket = new WebSocket("ws://localhost:8787/team-notes");
socket.binaryType = "arraybuffer";
socket.onopen = () => socket.send(engine.joinMessage());
socket.onmessage = (event) => {
	const frame = new Uint8Array(event.data as ArrayBuffer);
	if (doc === undefined) {
		doc = engine.joinSync(frame, 2);
	} else {
		doc.receiveSync(frame).reply.forEach((reply) => socket.send(reply));
	}
};
```

In the browser, [`@canvist/web/collab`](#put-editors-in-a-room) manages the WebSocket, reconnection, and incremental canvas relayout for you.

## Check what clients send

A peer can write blocks or attributes that a stricter schema doesn't register. canvist hides content it doesn't understand instead of deleting it, and `validate()` tells you about it:

```ts
import { createEngine } from "@canvist/collab";

const engine = await createEngine();
const doc = engine.parse("markdown", "# Shared");
doc.share(1);

console.log(doc.validate());
// { rejectedBlocks: 0, waiting: false }
```

- `rejectedBlocks` counts shared blocks the schema rejected. They stay in the CRDT state but not in the document.
- `waiting` is `true` while updates wait for earlier causal dependencies that haven't arrived yet.

## Use canvist Cloud Sync

Don't want to run a server? [canvist Cloud Sync](../cloud/sync.md) is a hosted `canvist-sync` v1 relay with Postgres persistence, short-lived client tokens, scalable presence, and webhooks. Browser editors connect directly:

```ts no_run
import { connect, createEditor } from "@canvist/web/collab";

// Your project's sync host, from canvist Cloud.
const SYNC_HOST = "sync.example.com";
// Your server mints a short-lived token with your API key.
const token = await fetch("/api/canvist-token").then((response) =>
	response.text()
);

const editor = await createEditor(document.querySelector("#editor")!);
connect(editor, {
	url: `wss://${SYNC_HOST}/v1/sync`,
	room: "team/notes",
	params: { token },
});
```

## Things to know

- **Splitting a block while someone edits its end is lossless.** Pressing Enter inserts a `SplitMarker` into the shared FugueMax text stream rather than copying text into a new block, so concurrent inserts, deletions, and formatting in the tail all survive in the second half at their exact positions.
- **Moving blocks is atomic.** `canvist_crdt` implements a commutative `MovableTree` CRDT: concurrent moves of the same block converge to a single copy with no cycles, and text typed concurrently into a moved block survives.
- **Undo is per person.** Each peer's undo only reverts its own changes, with O(1) coalescing for multi-frame canvas drags.

## Next

- [canvist Cloud Sync](../cloud/sync.md): hosted sync, tokens, and presence.
- [Server-side transforms](./server-transforms.md): edit shared documents from your server.
