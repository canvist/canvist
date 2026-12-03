/**
 * Ink and kinetic text through `@canvist/collab/full`: drawings and kinetic
 * text shared between native CRDT peers.
 *
 * @module
 */
import assert from "node:assert/strict";
import { test } from "node:test";

import { createEngine, ink, kinetic, paragraph } from "../src/full.ts";

test("peers share ink strokes and kinetic text across native CRDT updates", async () => {
	using engine = await createEngine([paragraph, ink, kinetic]);
	using server = engine.fromJson({
		type: "doc",
		content: [
			{ type: "ink" },
			{ type: "paragraph", content: [{ type: "text", text: "Say hello" }] },
		],
	});
	server.share(1);
	server.commands.addInkStroke({ ink: 0, points: [1, 2, 3, 4] });
	server.takeUpdates();

	using peer = engine.fromState(server.encodeState(), 2);
	assert.deepEqual(peer.query.inks(), [{ height: 400, strokes: 1 }]);

	peer.select({ path: [1], offset: 4 }, { path: [1], offset: 9 });
	peer.commands.setKineticEffect({ effect: "rainbow" });
	peer.takeUpdates().forEach((update) =>
		assert.equal(server.applyUpdate(update), true)
	);

	server.select({ path: [1], offset: 5 }, { path: [1], offset: 6 });
	assert.equal(server.query.kineticEffect(), "rainbow");
	assert.deepEqual(server.query.inks(), [{ height: 400, strokes: 1 }]);
	assert.deepEqual(server.validate(), { rejectedBlocks: 0, waiting: false });
});
