/**
 * Tables through `@canvist/collab/full`: peers changing a table while others
 * type converge through native CRDT updates.
 *
 * @module
 */
import assert from "node:assert/strict";
import { test } from "node:test";

import { createEngine, starterKit, table } from "../src/full.ts";

const withTable = [...starterKit, table] as const;

test("peers changing a table while others type converge through native CRDT updates", async () => {
	using engine = await createEngine(withTable);
	using first = engine.parse("markdown", "| a | b |\n| --- | --- |\n| c | d |");
	first.share(1);

	using second = engine.fromState(first.encodeState(), 2);

	first.select({ path: [0, 0, 0, 0], offset: 0 });
	first.commands.addRowAfter();
	second.select({ path: [0, 1, 1, 0], offset: 1 });
	second.insertText("!");
	second.commands.setCellAttribute({ name: "align", value: "right" });

	const fromFirst = first.takeUpdates();
	const fromSecond = second.takeUpdates();
	fromSecond.forEach((update) => first.applyUpdate(update));
	fromFirst.forEach((update) => second.applyUpdate(update));

	assert.deepEqual(first.toJson(), second.toJson());
	assert.equal(
		first.export("markdown"),
		"| a | b |\n| --- | --- |\n|  |  |\n| c | d! |",
	);
	using third = engine.fromState(first.encodeState(), 3);
	assert.deepEqual(third.toJson(), first.toJson());
	assert.deepEqual(first.validate(), { rejectedBlocks: 0, waiting: false });
});
