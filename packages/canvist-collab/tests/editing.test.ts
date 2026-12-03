/**
 * The editing helpers beyond the StarterKit between collaborative peers:
 * alignment edits converge across peers and survive snapshot reloads.
 *
 * @module
 */
import assert from "node:assert/strict";
import { test } from "node:test";

import { createEngine, starterKit, textAlign } from "../src/full.ts";

test("peers edit alignment concurrently and converge on it", async () => {
	using engine = await createEngine([...starterKit, textAlign]);
	using server = engine.parse("markdown", "# Title\n\nBody");
	server.share(1);
	using other = engine.fromState(server.encodeState(), 2);

	server.select({ path: [0], offset: 0 });
	server.commands.setTextAlign({ alignment: "center" });
	other.select({ path: [1], offset: 0 });
	other.commands.setTextAlign({ alignment: "right" });

	const fromServer = server.takeUpdates();
	const fromOther = other.takeUpdates();
	fromServer.forEach((update) => other.applyUpdate(update));
	fromOther.forEach((update) => server.applyUpdate(update));

	assert.deepEqual(server.toJson(), other.toJson());
	assert.equal(
		server.export("html"),
		'<h1 style="text-align: center">Title</h1><p style="text-align: right">Body</p>',
	);

	using lateJoiner = engine.fromState(server.encodeState(), 3);
	assert.deepEqual(lateJoiner.toJson(), server.toJson());
	assert.deepEqual(lateJoiner.validate(), {
		rejectedBlocks: 0,
		waiting: false,
	});
});
