/**
 * The document tools through `@canvist/collab/full`: comments shared between
 * native CRDT peers.
 *
 * @module
 */
import assert from "node:assert/strict";
import { test } from "node:test";

import { comments, createEngine, starterKit } from "../src/full.ts";

test("peers share comment marks and add their own over native CRDT updates", async () => {
	using engine = await createEngine([...starterKit, comments]);
	using server = engine.parse("text", "Shared words");
	server.share(1);
	server.select({ path: [0], offset: 0 }, { path: [0], offset: 6 });
	server.commands.setComment({ threadId: "a" });
	server.takeUpdates();

	using peer = engine.fromState(server.encodeState(), 2);
	assert.deepEqual(peer.query.comments(), [{ threadId: "a", text: "Shared" }]);

	peer.select({ path: [0], offset: 7 }, { path: [0], offset: 12 });
	peer.commands.setComment({ threadId: "b" });
	peer.takeUpdates().forEach((update) =>
		assert.equal(server.applyUpdate(update), true)
	);

	assert.deepEqual(server.query.comments(), [
		{ threadId: "a", text: "Shared" },
		{ threadId: "b", text: "words" },
	]);
	assert.deepEqual(server.validate(), { rejectedBlocks: 0, waiting: false });
});
