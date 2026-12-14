/**
 * Unit tests for web measurement pair-kerning cache, batched Canvas2D painting,
 * scroll-strip blitting, and incremental accessibility mirror patching.
 *
 * @module
 */
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { CanvasMeasurer } from "../src/measure.ts";
import { AccessibilityMirror } from "../src/mirror.ts";
import {
	CanvasPainter,
	OP_CHECKBOX,
	OP_CLEAR_ALL,
	OP_CLIP_BEGIN,
	OP_CLIP_END,
	OP_RECT,
	OP_SCROLL_BLIT,
	OP_SQUIGGLE,
	OP_STROKE,
	OP_TEXT,
} from "../src/paint.ts";

const EMPTY_U32 = new Uint32Array(0);
const EMPTY_F32 = new Float32Array(0);
const COLOR_WHITE = 0xffffffff;
const COLOR_INK = 0x112233ff;

/** Minimal mock Document + Canvas2D for unit-testing `CanvasMeasurer`. */
function mockMeasureDocument(
	widthOf: (text: string, font: string) => number,
): { document: Document; measureCalls: () => number; resetCalls: () => void } {
	let calls = 0;
	const context = {
		font: "",
		fontKerning: "normal",
		fontVariantCaps: "normal",
		textRendering: "auto",
		letterSpacing: "0px",
		wordSpacing: "0px",
		measureText(text: string): { width: number } {
			calls += 1;

			return { width: widthOf(text, this.font) };
		},
	};
	const makeEl = (): Record<string, unknown> => {
		const node: Record<string, unknown> = {
			style: {},
			textContent: "",
			firstChild: {},
			lastChild: {},
			setAttribute() {},
			append() {},
			remove() {},
			getContext: () => context,
			getBoundingClientRect() {
				const text = String(node.textContent ?? "");
				const css = String((node.style as { cssText?: string }).cssText ?? "");
				const fontMatch = /font:([^;]+)/.exec(css);

				return {
					top: 0,
					bottom: 16,
					left: 0,
					height: 20,
					width: widthOf(text, fontMatch?.[1] ?? context.font),
				};
			},
		};

		return node;
	};
	const document = {
		body: { append() {} },
		createElement: () => makeEl(),
		createRange: () => ({
			setStart() {},
			setEnd() {},
			selectNodeContents() {},
			getBoundingClientRect: () => ({ top: 2, bottom: 18, width: 10 }),
		}),
	};

	return {
		document: document as unknown as Document,
		measureCalls: () => calls,
		resetCalls: () => {
			calls = 0;
		},
	};
}

/** Recording Canvas2D context mock for `CanvasPainter` tests. */
function mockPaintCanvas() {
	const log: string[] = [];
	const counts = { fontWrites: 0, fillWrites: 0 };
	let currentFont = "";
	let currentFill = "";

	const ctx = {
		fontKerning: "",
		fontVariantCaps: "",
		textRendering: "",
		wordSpacing: "",
		textAlign: "",
		textBaseline: "",
		letterSpacing: "",
		direction: "",
		strokeStyle: "",
		lineWidth: 0,
		lineCap: "",
		lineJoin: "",
		get font() {
			return currentFont;
		},
		set font(value: string) {
			counts.fontWrites += 1;
			currentFont = value;
		},
		get fillStyle() {
			return currentFill;
		},
		set fillStyle(value: string) {
			counts.fillWrites += 1;
			currentFill = value;
		},
		setTransform(
			a: number,
			_b: number,
			_c: number,
			d: number,
			e: number,
			f: number,
		) {
			log.push(`transform(${a},${d},${e},${f})`);
		},
		save() {
			log.push("save");
		},
		restore() {
			log.push("restore");
		},
		beginPath() {
			log.push("beginPath");
		},
		rect(x: number, y: number, w: number, h: number) {
			log.push(`rect(${x},${y},${w},${h})`);
		},
		roundRect(x: number, y: number, w: number, h: number, r: number) {
			log.push(`roundRect(${x},${y},${w},${h},${r})`);
		},
		clip() {
			log.push("clip");
		},
		fill() {
			log.push("fill");
		},
		fillRect(x: number, y: number, w: number, h: number) {
			log.push(`fillRect(${x},${y},${w},${h})`);
		},
		fillText(text: string, x: number, y: number) {
			log.push(`fillText(${text}@${x},${y})`);
		},
		drawImage(
			_img: unknown,
			sx: number,
			sy: number,
			sw: number,
			sh: number,
			dx: number,
			dy: number,
			dw: number,
			dh: number,
		) {
			log.push(`drawImage(${sx},${sy},${sw}x${sh}->${dx},${dy},${dw}x${dh})`);
		},
		moveTo() {},
		lineTo() {},
		quadraticCurveTo() {},
		stroke() {
			log.push("stroke");
		},
	};
	const canvas = { width: 0, height: 0, getContext: () => ctx };

	return {
		canvas: canvas as unknown as HTMLCanvasElement,
		log,
		counts,
	};
}

class FakeDomNode {
	readonly tag: string;
	className = "";
	readonly style: Record<string, string> = {};
	readonly childNodes: FakeDomNode[] = [];
	html: string;
	ownerDocument: unknown;

	constructor(tag: string, html = "") {
		this.tag = tag;
		this.html = html;
	}

	get firstElementChild(): FakeDomNode | null {
		return this.childNodes[0] ?? null;
	}

	set innerHTML(value: string) {
		this.html = value;
		this.childNodes.length = 0;
		const docMatch = /^<div class="cv-doc">(.*)<\/div>$/.exec(value);

		if (docMatch === null) return;
		const root = new FakeDomNode("div", value);
		root.className = "cv-doc";

		for (const match of (docMatch[1] ?? "").matchAll(/<p>[^<]*<\/p>/g)) {
			root.childNodes.push(new FakeDomNode("p", match[0]));
		}

		this.childNodes.push(root);
	}

	isEqualNode(other: FakeDomNode): boolean {
		return this.html === other.html;
	}

	replaceChild(next: FakeDomNode, old: FakeDomNode): FakeDomNode {
		this.childNodes[this.childNodes.indexOf(old)] = next;

		return old;
	}

	removeChild(old: FakeDomNode): FakeDomNode {
		this.childNodes.splice(this.childNodes.indexOf(old), 1);

		return old;
	}

	insertBefore(node: FakeDomNode, before: FakeDomNode | null): FakeDomNode {
		const idx = before === null
			? this.childNodes.length
			: this.childNodes.indexOf(before);
		this.childNodes.splice(idx, 0, node);

		return node;
	}

	setAttribute() {}

	append(child: FakeDomNode) {
		this.childNodes.push(child);
	}

	remove() {}
}

describe("CanvasMeasurer pair-kerning fast path", () => {
	it("produces exact kerning advances with fewer measureText calls and falls back on contextual shaping", () => {
		const kerns: Record<string, number> = { AV: -1.5, To: -0.75 };
		const widthOf = (text: string): number => {
			let width = 0;

			for (let i = 0; i < text.length; i += 1) {
				width += text[i] === "i" ? 4 : 10;
				if (i + 1 < text.length) width += kerns[text.slice(i, i + 2)] ?? 0;
			}

			return text.includes("xyz") ? width - 3 : width;
		};

		const { document, measureCalls, resetCalls } = mockMeasureDocument(widthOf);
		const measurer = new CanvasMeasurer(document);
		measurer.addFont(0, "normal 400 16px Inter");

		measurer.measure(
			EMPTY_U32,
			EMPTY_U32,
			EMPTY_F32,
			new Uint32Array([0]),
			"AV",
			new Uint32Array([2]),
		);

		const words = ["WAVE", "To", "avatar", "paragraph"];
		const advances = measurer.measure(
			EMPTY_U32,
			EMPTY_U32,
			EMPTY_F32,
			new Uint32Array(words.length),
			words.join(""),
			Uint32Array.from(words, (word) => word.length),
		);
		assert.deepEqual(Array.from(advances.slice(0, 4)), [10, 8.5, 10, 10]);
		assert.deepEqual(Array.from(advances.slice(4, 6)), [9.25, 10]);

		resetCalls();
		const repeat = ["WAVE", "To", "WAVE", "avatar", "To", "paragraph"];
		measurer.measure(
			EMPTY_U32,
			EMPTY_U32,
			EMPTY_F32,
			new Uint32Array(repeat.length),
			repeat.join(""),
			Uint32Array.from(repeat, (word) => word.length),
		);
		assert.equal(measureCalls(), 4);

		const contextual = measurer.measure(
			EMPTY_U32,
			EMPTY_U32,
			EMPTY_F32,
			new Uint32Array([0]),
			"axyzb",
			new Uint32Array([5]),
		);
		assert.equal(
			Array.from(contextual).reduce((a, b) => a + b, 0),
			widthOf("axyzb"),
		);
	});

	it("forgets only requested families while keeping unrelated fonts cached", () => {
		const { document, measureCalls, resetCalls } = mockMeasureDocument(
			(text, font) => text.length * (font.includes("Mono") ? 8 : 10),
		);
		const measurer = new CanvasMeasurer(document);
		measurer.addFont(0, "normal 400 16px Inter");
		measurer.addFont(1, "normal 400 16px Mono");

		measurer.measure(
			EMPTY_U32,
			EMPTY_U32,
			EMPTY_F32,
			new Uint32Array([0, 1]),
			"abxy",
			new Uint32Array([2, 2]),
		);
		measurer.forget(["Inter"]);
		resetCalls();

		const mono = measurer.measure(
			EMPTY_U32,
			EMPTY_U32,
			EMPTY_F32,
			new Uint32Array([1]),
			"xy",
			new Uint32Array([2]),
		);
		assert.deepEqual(Array.from(mono), [8, 8]);
		assert.equal(measureCalls(), 0);
	});
});

describe("CanvasPainter", () => {
	it("executes all opcodes, deduplicates state, and blits scroll strips in device space", () => {
		const { canvas, log, counts } = mockPaintCanvas();
		const painter = new CanvasPainter(
			canvas,
			(id) => `normal 400 16px Font${id}`,
		);
		painter.resize(400, 200, 2, 800, 400);
		log.length = 0;
		counts.fontWrites = 0;
		counts.fillWrites = 0;

		const colors = new Uint32Array([COLOR_WHITE, COLOR_INK]);
		const frameOps = new Float32Array([
			OP_CLEAR_ALL,
			0,
			OP_RECT,
			10,
			20,
			30,
			40,
			0,
			1,
			OP_RECT,
			10,
			20,
			30,
			40,
			4,
			1,
			OP_TEXT,
			0,
			1,
			5,
			25,
			0,
			0,
			0,
			5,
			OP_TEXT,
			0,
			1,
			50,
			25,
			0,
			0,
			5,
			5,
			OP_SQUIGGLE,
			0,
			30,
			20,
			1,
			1,
			OP_STROKE,
			2,
			1,
			2,
			0,
			0,
			10,
			10,
			OP_CHECKBOX,
			2,
			2,
			14,
			14,
			1,
		]);
		painter.paint(frameOps, colors, "HelloWorld");

		assert.equal(counts.fontWrites, 1);
		assert.equal(counts.fillWrites, 3);
		assert.ok(log.includes("fillText(Hello@5,25)"));
		assert.ok(log.includes("fillText(World@50,25)"));
		assert.ok(log.includes("roundRect(10,20,30,40,4)"));

		log.length = 0;
		const scrollOps = new Float32Array([
			OP_SCROLL_BLIT,
			40,
			0,
			360,
			OP_CLIP_BEGIN,
			1,
			0,
			180,
			400,
			20,
			0,
			OP_CLIP_END,
		]);
		painter.paint(scrollOps, colors, "");
		assert.deepEqual(log.slice(0, 4), [
			"transform(1,1,0,0)",
			"drawImage(0,40,800x360->0,0,800x360)",
			"transform(2,2,0,0)",
			"save",
		]);
		assert.ok(log.includes("clip"));
		assert.ok(log.includes("restore"));
	});
});

describe("AccessibilityMirror", () => {
	it("skips identical HTML refreshes and patches only changed top-level children", () => {
		const fakeDoc = {
			createElement(tag: string) {
				if (tag === "template") {
					const content = new FakeDomNode("fragment");

					return {
						content,
						set innerHTML(value: string) {
							content.innerHTML = value;
						},
					};
				}

				const node = new FakeDomNode(tag);
				node.ownerDocument = fakeDoc;

				return node;
			},
		};
		const parent = new FakeDomNode("div");
		parent.ownerDocument = fakeDoc;

		let html = `<div class="cv-doc"><p>one</p><p>two</p><p>three</p></div>`;
		const origWindow = (globalThis as { window?: unknown }).window;
		(globalThis as { window?: unknown }).window = {
			setTimeout: () => 1,
			clearTimeout: () => {},
		};
		try {
			const mirror = new AccessibilityMirror(
				parent as unknown as HTMLElement,
				"Editor",
				() => html,
			);
			mirror.refresh();
			const liveRoot = parent.childNodes[0]!.firstElementChild!;
			const firstBefore = liveRoot.childNodes[0];
			const thirdBefore = liveRoot.childNodes[2];

			html = `<div class="cv-doc"><p>one</p><p>TWO</p><p>three</p></div>`;
			mirror.refresh();
			assert.equal(liveRoot.childNodes[0], firstBefore);
			assert.equal(liveRoot.childNodes[1]?.html, "<p>TWO</p>");
			assert.equal(liveRoot.childNodes[2], thirdBefore);
			mirror.dispose();
		} finally {
			(globalThis as { window?: unknown }).window = origWindow;
		}
	});
});
