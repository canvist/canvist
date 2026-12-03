/**
 * Details, callouts, and math through `@canvist/collab/full`: peers editing
 * them concurrently converge through native CRDT updates.
 *
 * @module
 */
import assert from "node:assert/strict";
import { test } from "node:test";

import {
	callout,
	createEngine,
	details,
	mathematics,
	starterKit,
} from "../src/full.ts";

const blocks = [...starterKit, details, callout, mathematics] as const;

test("peers editing blocks concurrently converge through native CRDT updates", async () => {
	using engine = await createEngine(blocks);
	using first = engine.parse(
		"markdown",
		"> [!NOTE]\n> Careful\n\n<details open>\n<summary>Sum</summary>\n\nBody\n\n</details>",
	);
	first.share(1);

	using second = engine.fromState(first.encodeState(), 2);
	assert.deepEqual(second.toJson(), first.toJson());

	first.select({ path: [0, 0], offset: 0 });
	first.commands.setCalloutType({ type: "warning" });
	first.select({ path: [1, 0], offset: 0 });
	first.commands.toggleDetailsOpen();
	second.select({ path: [0, 0], offset: 7 });
	second.insertText(" now");
	second.select({ path: [1, 1, 0], offset: 4 });
	second.commands.insertInlineMath({ latex: "x" });

	const fromFirst = first.takeUpdates();
	const fromSecond = second.takeUpdates();
	fromSecond.forEach((update) => first.applyUpdate(update));
	fromFirst.forEach((update) => second.applyUpdate(update));

	assert.deepEqual(first.toJson(), second.toJson());
	assert.equal(
		first.export("markdown"),
		"> [!WARNING]\n> Careful now\n\n<details>\n<summary>Sum</summary>\n\nBody$x$\n\n</details>",
	);
	using third = engine.fromState(first.encodeState(), 3);
	assert.deepEqual(third.toJson(), first.toJson());
	assert.deepEqual(first.validate(), { rejectedBlocks: 0, waiting: false });
});
