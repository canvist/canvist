/**
 * The example server end to end, under Deno: HTTP conversion, and two native
 * canvist clients editing one room through the `canvist-sync` v1 endpoint.
 *
 * @module
 */
import assert from "node:assert/strict";
import { test } from "node:test";

import {
	type CollabDoc,
	type CollabEngine,
	createEngine,
	type StarterKit,
} from "../../src/mod.ts";
import { start } from "./main.ts";

/** A native `canvist-sync` v1 client over a WebSocket. */
class Client {
	doc: CollabDoc<StarterKit> | undefined;
	readonly #engine: CollabEngine<StarterKit>;
	readonly #clientId: number;
	readonly #socket: WebSocket;

	constructor(engine: CollabEngine<StarterKit>, clientId: number, url: string) {
		this.#engine = engine;
		this.#clientId = clientId;
		this.#socket = new WebSocket(url);
		this.#socket.binaryType = "arraybuffer";
		this.#socket.onopen = () => this.#socket.send(engine.joinMessage());
		this.#socket.onmessage = (event: MessageEvent<ArrayBuffer>) =>
			this.#receive(new Uint8Array(event.data));
	}

	text(): string {
		return this.doc?.export("text") ?? "";
	}

	type(block: number, at: number, text: string): void {
		if (this.doc === undefined) {
			throw new Error("client has not synced yet");
		}

		this.doc.select({ path: [block], offset: at });
		this.doc.insertText(text);

		for (const message of this.doc.flushSync()) {
			this.#socket.send(message);
		}
	}

	close(): void {
		this.#socket.close();
		this.doc?.[Symbol.dispose]();
	}

	#receive(data: Uint8Array): void {
		if (this.doc === undefined) {
			this.doc = this.#engine.joinSync(data, this.#clientId);
			return;
		}

		const { reply } = this.doc.receiveSync(data);

		for (const message of reply) {
			this.#socket.send(message);
		}
	}
}

async function until(condition: () => boolean, what: string): Promise<void> {
	const deadline = Date.now() + 5_000;

	while (!condition()) {
		assert.ok(Date.now() < deadline, `timed out waiting for ${what}`);
		await new Promise((resolve) => setTimeout(resolve, 10));
	}
}

test("converts Markdown over HTTP and syncs clients through a room", async () => {
	using engine = await createEngine();
	const server = await start(0);
	const base = `http://localhost:${server.addr.port}`;
	const clients: Client[] = [];

	try {
		const converted = await fetch(`${base}/convert?from=markdown&to=json`, {
			method: "POST",
			body: "# Hi **there**",
		});
		const json = await converted.json() as { content: { type: string }[] };
		assert.equal(json.content[0]?.type, "heading");

		const unknown = await fetch(`${base}/convert?from=docx`, {
			method: "POST",
			body: "",
		});
		assert.equal(unknown.status, 400);
		await unknown.body?.cancel();

		const url = `ws://localhost:${server.addr.port}/sync/notes`;
		const alice = new Client(engine, 2, url);
		const bob = new Client(engine, 3, url);
		clients.push(alice, bob);
		await until(
			() =>
				alice.text().includes("Shared notes") &&
				bob.text().includes("Shared notes"),
			"both clients to sync",
		);

		alice.type(1, 0, "Alice says hi. ");
		await until(
			() => bob.text().includes("Alice says hi."),
			"bob to see alice's edit",
		);

		const room = await fetch(`${base}/rooms/notes?format=markdown`);
		assert.equal(
			await room.text(),
			"# Shared notes\n\nAlice says hi. Edit me together.",
		);
	} finally {
		clients.forEach((client) => client.close());
		await server.shutdown();
	}
});
