/**
 * Two canvist peers catching up by version vector, and speaking the
 * `canvist-sync` v1 binary sync protocol to each other.
 *
 * @module
 */
import assert from "node:assert/strict";
import { test } from "node:test";

import { createEngine } from "../src/mod.ts";

test("a peer sends what another is missing, by its version vector", async () => {
	using engine = await createEngine();
	using server = engine.parse("markdown", "Hello world");
	server.share(1);
	using peer = engine.fromState(server.encodeState(), 2);

	peer.selectAll();
	peer.commands.toggleBold();

	assert.equal(server.applyUpdate(peer.encodeDiff(server.stateVector())), true);
	assert.equal(server.export("html"), "<p><strong>Hello world</strong></p>");
});

test("peers greet, reply, and flush their changes as canvist-sync messages", async () => {
	using engine = await createEngine();
	using server = engine.parse("markdown", "Hello");
	server.share(1);
	using peer = engine.fromState(server.encodeState(), 2);

	for (const message of peer.receiveSync(server.syncStart()).reply) {
		server.receiveSync(message);
	}

	peer.select({ path: [0], offset: 5 });
	peer.insertText("!");
	const changes = peer.flushSync();

	assert.ok(changes.length > 0);
	assert.ok(changes.some((message) => server.receiveSync(message).changed));
	assert.equal(server.export("text"), "Hello!");
	assert.deepEqual(peer.flushSync(), []);
});

test("a client with no local state joins a room through joinMessage and joinSync", async () => {
	using engine = await createEngine();
	using server = engine.parse("markdown", "# Welcome\n\nBody");
	server.share(1);

	// Non-step-2 messages (such as the server's syncStart greeting) return undefined.
	assert.equal(engine.joinSync(server.syncStart(), 2), undefined);

	const { reply } = server.receiveSync(engine.joinMessage());
	let joined;
	for (const message of reply) {
		joined ??= engine.joinSync(message, 2);
	}

	assert.ok(joined !== undefined);
	using peer = joined;
	assert.equal(peer.export("markdown"), "# Welcome\n\nBody");
});
