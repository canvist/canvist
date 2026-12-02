/** Remote block nesting is bounded in the actual WebAssembly entry points. */
import assert from "node:assert/strict";
import { test } from "node:test";

import { createEngine, isCanvistError } from "../src/mod.ts";

const KIND_DOC_BLOCK = 100n;
const SLOT_BLOCK_TYPE = 101n;
const DOC_BLOCK_PEER = (1n << 62n) | 1n;
const AUTHOR_PEER = 1n;
const TAG_INSERT_NODE = 1;
const TAG_SET_DELETED = 3;
const TAG_SET_PROP = 5;
const VAL_TAG_STR = 4;
const UTF8 = new TextEncoder();

interface NodeId {
	readonly peer: bigint;
	readonly seq: number;
}

const ROOT: NodeId = { peer: 0n, seq: 0 };

/** Minimal LEB128 writer for crafting raw `CVDL` v1 delta test fixtures. */
class DeltaWriter {
	readonly #bytes: number[] = [];

	raw(bytes: Uint8Array): void {
		for (const byte of bytes) {
			this.#bytes.push(byte);
		}
	}

	u8(value: number): void {
		this.#bytes.push(value & 0xff);
	}

	varU64(value: bigint): void {
		let remaining = value;

		do {
			let byte = Number(remaining & 0x7fn);
			remaining >>= 7n;

			if (remaining !== 0n) {
				byte |= 0x80;
			}

			this.#bytes.push(byte);
		} while (remaining !== 0n);
	}

	nodeId(id: NodeId): void {
		this.varU64(id.peer);
		this.varU64(BigInt(id.seq));
	}

	stamp(lamport: bigint): void {
		this.varU64(lamport);
		this.varU64(AUTHOR_PEER);
	}

	str(text: string): void {
		const encoded = UTF8.encode(text);
		this.varU64(BigInt(encoded.length));
		this.raw(encoded);
	}

	finish(): Uint8Array {
		return Uint8Array.from(this.#bytes);
	}
}

/** Encode a chain of `depth` nested blockquote nodes under `parent`. */
function encodeNestedDelta(
	depth: number,
	firstSeq = 0,
	parent: NodeId = ROOT,
	firstLamport = 1n,
): {
	readonly bytes: Uint8Array;
	readonly bottom: NodeId;
	readonly nextLamport: bigint;
} {
	const writer = new DeltaWriter();
	writer.raw(UTF8.encode("CVDL"));
	writer.u8(1);
	writer.varU64(BigInt(depth * 2));

	let current = parent;
	let lamport = firstLamport;

	for (let index = 0; index < depth; index++) {
		const node: NodeId = { peer: DOC_BLOCK_PEER, seq: firstSeq + index };

		// InsertNode(node, KIND_DOC_BLOCK, current, FracKey(0, []), stamp, flags=0)
		writer.u8(TAG_INSERT_NODE);
		writer.nodeId(node);
		writer.varU64(KIND_DOC_BLOCK);
		writer.nodeId(current);
		writer.varU64(0n);
		writer.varU64(0n);
		writer.stamp(lamport++);
		writer.u8(0);

		// SetProp(node, Slot(SLOT_BLOCK_TYPE), Str("blockquote"), stamp)
		writer.u8(TAG_SET_PROP);
		writer.nodeId(node);
		writer.u8(0);
		writer.varU64(SLOT_BLOCK_TYPE);
		writer.u8(VAL_TAG_STR);
		writer.str("blockquote");
		writer.stamp(lamport++);

		current = node;
	}

	return { bytes: writer.finish(), bottom: current, nextLamport: lamport };
}

/** Encode a single `SetDeleted(node, true)` delta to prune an over-depth node. */
function encodeDeleteDelta(node: NodeId, lamport: bigint): Uint8Array {
	const writer = new DeltaWriter();
	writer.raw(UTF8.encode("CVDL"));
	writer.u8(1);
	writer.varU64(1n);
	writer.u8(TAG_SET_DELETED);
	writer.nodeId(node);
	writer.u8(1);
	writer.stamp(lamport);
	return writer.finish();
}

/** Assert a handled collaboration error rather than a WebAssembly trap. */
function isDepthError(error: unknown): boolean {
	return isCanvistError(error) && error.code === "collab" &&
		/shared block nesting exceeds the limit of 64 levels/.test(error.message);
}

test("fromState accepts trees at the nesting boundary", async () => {
	using engine = await createEngine();

	for (const depth of [63, 64]) {
		const { bytes } = encodeNestedDelta(depth);
		using doc = engine.fromState(bytes, 2);
		assert.deepEqual(doc.validate(), { rejectedBlocks: 0, waiting: false });
	}
});

test("fromState rejects over-depth trees with a collaboration error", async () => {
	using engine = await createEngine();

	for (const depth of [65, 1024]) {
		const { bytes } = encodeNestedDelta(depth);
		assert.throws(() => engine.fromState(bytes, 2), isDepthError);
	}
});

test("applyUpdate rejects incremental excess without changing the snapshot", async () => {
	using engine = await createEngine();
	const base = encodeNestedDelta(64, 0, ROOT, 1n);
	using doc = engine.fromState(base.bytes, 2);
	doc.takeUpdates();
	const before = doc.snapshot();

	const excess = encodeNestedDelta(1, 64, base.bottom, base.nextLamport);
	assert.throws(() => doc.applyUpdate(excess.bytes), isDepthError);
	assert.deepEqual(doc.snapshot(), before);
	assert.deepEqual(doc.takeUpdates(), []);

	const prune = encodeDeleteDelta(excess.bottom, excess.nextLamport);
	assert.equal(doc.applyUpdate(prune), true);
	assert.deepEqual(doc.validate(), { rejectedBlocks: 0, waiting: false });
});
