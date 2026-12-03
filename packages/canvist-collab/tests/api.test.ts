/**
 * Native CRDT collaboration: peers join with `fromState`, merge concurrent
 * formatting and edits, and preserve edits in split block tails losslessly.
 *
 * @module
 */
import assert from "node:assert/strict";
import { test } from "node:test";

import { createEngine } from "../src/mod.ts";

test("peers share, format, and converge through native CRDT updates", async () => {
	using engine = await createEngine();
	using server = engine.parse("markdown", "# Title\n\nBody");
	server.share(1);

	using peer = engine.fromState(server.encodeState(), 2);
	assert.equal(peer.export("markdown"), "# Title\n\nBody");

	peer.select({ path: [1], offset: 4 });
	peer.insertText(" text");
	peer.select({ path: [1], offset: 5 }, { path: [1], offset: 9 });
	peer.commands.toggleBold();

	for (const update of peer.takeUpdates()) {
		assert.equal(server.applyUpdate(update), true);
	}
	assert.equal(server.export("markdown"), "# Title\n\nBody **text**");

	server.select({ path: [0], offset: 0 }, { path: [0], offset: 5 });
	server.commands.toggleItalic();

	for (const update of server.takeUpdates()) {
		assert.equal(peer.applyUpdate(update), true);
	}
	assert.equal(peer.export("markdown"), "# *Title*\n\nBody **text**");
	assert.deepEqual(server.validate(), { rejectedBlocks: 0, waiting: false });
});

test("splitting a block preserves concurrent typing in the tail losslessly", async () => {
	using engine = await createEngine();
	using alice = engine.parse("markdown", "Hello world");
	alice.share(1);
	using bob = engine.fromYjs(alice.encodeState(), 2);

	// Alice splits between "Hello" and " world" while Bob appends to the tail.
	alice.select({ path: [0], offset: 5 });
	alice.press("Enter");
	bob.select({ path: [0], offset: 11 });
	bob.insertText("!");

	const fromAlice = alice.takeUpdates();
	const fromBob = bob.takeUpdates();
	fromBob.forEach((update) => alice.applyUpdate(update));
	fromAlice.forEach((update) => bob.applyUpdate(update));

	assert.equal(alice.export("text"), "Hello\n world!");
	assert.equal(bob.export("text"), alice.export("text"));
});
