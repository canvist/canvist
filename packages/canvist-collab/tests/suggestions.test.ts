/**
 * Mentions, hashtags, and emoji shared between native CRDT peers: concurrent
 * atom insertions, per-peer undo, and cross-peer hashtag updates.
 *
 * @module
 */
import assert from "node:assert/strict";
import { test } from "node:test";

import { createEngine, emoji, hashtag, mention } from "../src/full.ts";

const atoms = [mention, hashtag, emoji] as const;

/** Deliver each peer's pending updates to the other. */
function sync(
	first: {
		takeUpdates(): Uint8Array[];
		applyUpdate(update: Uint8Array): boolean;
	},
	second: {
		takeUpdates(): Uint8Array[];
		applyUpdate(update: Uint8Array): boolean;
	},
): void {
	const fromFirst = first.takeUpdates();
	const fromSecond = second.takeUpdates();
	fromFirst.forEach((update) => second.applyUpdate(update));
	fromSecond.forEach((update) => first.applyUpdate(update));
}

test("two peers adding atoms concurrently converge", async () => {
	using firstEngine = await createEngine(atoms, { client: 1 });
	using secondEngine = await createEngine(atoms, { client: 2 });
	using first = firstEngine.parse("text", "Hello world");
	first.share(1);
	using second = secondEngine.fromState(first.encodeState(), 2);

	first.select({ path: [0], offset: 5 });
	first.typeText(" @gr");
	first.commands.insertMention({ id: "3", label: "Grace" });
	second.select({ path: [0], offset: 5 });
	second.typeText(" :rocket: #wasm ");
	sync(first, second);

	const strip = (json: unknown) =>
		JSON.stringify((json as { content: unknown }).content);
	assert.equal(strip(first.toJson()), strip(second.toJson()));
	assert.equal(first.export("html"), second.export("html"));
	assert.match(first.export("html"), /data-label="Grace"/);
	assert.match(first.export("html"), /data-name="rocket"/);
	assert.deepEqual(first.query.hashtags(), ["wasm"]);
	assert.deepEqual(second.validate(), { rejectedBlocks: 0, waiting: false });

	assert.equal(first.undo(), true);
	sync(first, second);
	assert.doesNotMatch(second.export("html"), /data-type="mention"/);
	assert.equal(first.export("html"), second.export("html"));
});

test("peers exchange mentions, emoji, and hashtags across native CRDT updates", async () => {
	using engine = await createEngine(atoms);
	using server = engine.create();
	server.share(1);
	server.typeText("@a");
	server.commands.insertMention({ id: "7", label: "Ada" });
	server.typeText(":wave: #team ");
	server.takeUpdates();

	using peer = engine.fromState(server.encodeState(), 2);
	assert.equal(peer.export("text"), "@Ada 👋 #team ");

	peer.select({ path: [0], offset: peer.export("text").length });
	peer.typeText("@z");
	peer.commands.insertMention({ id: "9", label: "Zed" });
	peer.typeText("#js ");
	peer.takeUpdates().forEach((update) =>
		assert.equal(server.applyUpdate(update), true)
	);

	assert.equal(server.export("text"), "@Ada 👋 #team @Zed #js ");
	assert.deepEqual(server.query.hashtags(), ["js", "team"]);
	assert.deepEqual(server.validate(), { rejectedBlocks: 0, waiting: false });
});
