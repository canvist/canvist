/**
 * Text measurement with the browser's own text engine.
 *
 * Layout asks for every segment it is missing in one batch per relayout,
 * and caches the answers by (font, segment). This side measures a batch
 * with `measureText` on a canvas whose text properties match the painting
 * canvas and the CSS that server-rendered HTML declares, so a word is the
 * same width in all three.
 *
 * @module
 */
import type { HostMeasurer } from "../wasm/canvist_web.js";

/**
 * Code units below this are never part of a multi-character grapheme
 * cluster: combining marks start at U+0300, and joiners, variation
 * selectors, and surrogates are all above it.
 */
const SIMPLE_TEXT_LIMIT = 0x300;

/** Scripts whose letters join: Arabic, Syriac, Thaana, N'Ko, Mandaic, and Mongolian. */
const JOINING =
	/[\u0600-\u07ff\u0800-\u08ff\u1800-\u18af\ufb50-\ufdff\ufe70-\ufeff]/u;

/** Text whose width tells which face a family list resolves to. */
const RESOLUTION_SAMPLE =
	"The quick brown fox jumps over the lazy dog 0123456789";
/** How far the DOM and canvas widths of the sample may differ and still be one face. */
const SAME_FACE_TOLERANCE = 0.05;

/** Letter sequences that fonts commonly draw as one ligature glyph, longest first. */
const LIGATURE_CANDIDATES = ["ffi", "ffl", "ff", "fi", "fl", "fj", "ft", "Th"];
/** The font size ligatures are probed at, in CSS px: large, so whole-pixel DOM rectangles barely round. */
const LIGATURE_PROBE_PX = 200;
/**
 * How far, as a share of the sequence's width, the DOM's caret edge inside
 * a sequence may sit from the canvas's before the sequence counts as a
 * ligature. Ligatures move it by 5% or more; WebKit's rounding at the
 * probe size moves it under 0.5%.
 */
const LIGATURE_TOLERANCE = 0.02;

/** Called after each batch with the fonts it used and the text in each. */
export type MeasureListener = (used: ReadonlyMap<string, string>) => void;

/**
 * The browser half of layout's `TextMeasurer`.
 *
 * Per-character advances come from measuring prefixes that end on grapheme
 * boundaries, so they sum to exactly the width `fillText` paints for the
 * whole segment (kerning and ligatures included), and caret stops fall
 * where the browser puts them. Each grapheme's advance goes to its first
 * scalar value; the rest of the cluster advances nothing.
 */
export class CanvasMeasurer implements HostMeasurer {
	readonly #document: Document;
	readonly #context: CanvasRenderingContext2D;
	readonly #fonts: string[] = [];
	readonly #graphemes = new Intl.Segmenter(undefined, {
		granularity: "grapheme",
	});
	readonly #listeners = new Set<MeasureListener>();
	/** Widths of single graphemes, grouped by canvas font string. */
	readonly #singles = new Map<string, Map<string, number>>();
	#currentSingles: Map<string, number> | undefined;
	/** How each font id is drawn and measured, once resolved. */
	readonly #resolved = new Map<number, Resolution>();
	/** Detected ligatures per face (style + weight + families, independent of size). */
	readonly #ligaturesByFace = new Map<string, Ligature[]>();
	#font = "";
	#measured = 0;
	#calls = 0;

	constructor(document: Document = globalThis.document) {
		const context = document.createElement("canvas").getContext("2d");

		if (context === null) {
			throw new Error("canvist needs a 2D canvas context to measure text");
		}

		context.fontKerning = "normal";
		context.fontVariantCaps = "normal";
		context.textRendering = "auto";
		context.letterSpacing = "0px";
		context.wordSpacing = "0px";
		this.#document = document;
		this.#context = context;
	}

	/** Segments measured so far. */
	get measured(): number {
		return this.#measured;
	}

	/** Batches measured so far. */
	get calls(): number {
		return this.#calls;
	}

	/** Hear about the fonts and text each batch measured, e.g. to load web fonts for that text. */
	listen(listener: MeasureListener): () => void {
		this.#listeners.add(listener);

		return () => this.#listeners.delete(listener);
	}

	/** Forget cached widths and resolved faces, which change when a web font finishes loading. */
	forget(): void {
		this.#singles.clear();
		this.#currentSingles = undefined;
		this.#resolved.clear();
		this.#ligaturesByFace.clear();
		this.#font = "";
	}

	paintFont(id: number): string {
		return this.#resolution(id).font;
	}

	#resolution(id: number): Resolution {
		let resolution = this.#resolved.get(id);

		if (resolution === undefined) {
			this.#probeAndResolve([], [id]);
			resolution = this.#resolved.get(id) ?? {
				font: this.#css(id),
				domWidths: false,
				ligatures: [],
			};
		}

		return resolution;
	}

	#matchCanvasFace(
		css: string,
		match: RegExpExecArray,
		dom: number,
	): Omit<Resolution, "ligatures"> {
		const [, prefix = "", list = ""] = match;
		const families = splitFamilies(list);

		for (let start = 0; start < families.length; start += 1) {
			const candidate = `${prefix} ${families.slice(start).join(", ")}`;
			this.#context.font = candidate;

			if (
				Math.abs(this.#context.measureText(RESOLUTION_SAMPLE).width - dom) <=
					SAME_FACE_TOLERANCE
			) {
				this.#font = "";

				return { font: candidate, domWidths: false };
			}
		}

		this.#font = "";

		return { font: css, domWidths: true };
	}

	addFont(id: number, css: string): void {
		// A replaced document numbers its fonts again, so an id can change font.
		if (this.#fonts[id] !== css) this.#resolved.delete(id);
		this.#fonts[id] = css;
	}

	measure(
		metrics: Uint32Array,
		lineFonts: Uint32Array,
		lineHeights: Float32Array,
		fonts: Uint32Array,
		text: string,
		lengths: Uint32Array,
	): Float32Array {
		const out: number[] = [];
		const hasListeners = this.#listeners.size > 0;
		const usedChunks = hasListeners ? new Map<string, string[]>() : null;
		const boxes = [
			...Array.from(
				metrics,
				(id) => ({ font: this.#css(id), lineHeight: null }),
			),
			...Array.from(lineFonts, (id, index) => ({
				font: this.#css(id),
				lineHeight: lineHeights[index] ?? 0,
			})),
		];

		// Collect every font id used in this batch that hasn't been resolved yet,
		// so box metrics, face resolution, and ligature detection share ONE DOM
		// append/layout/remove pass instead of 2N+1 sequential reflows.
		const unresolvedIds: number[] = [];
		const seenUnresolved = new Set<number>();
		for (let i = 0; i < fonts.length; i += 1) {
			const id = fonts[i] ?? 0;
			if (!this.#resolved.has(id) && !seenUnresolved.has(id)) {
				seenUnresolved.add(id);
				unresolvedIds.push(id);
			}
		}

		for (const box of this.#probeAndResolve(boxes, unresolvedIds)) {
			out.push(box[0], box[1]);
		}

		if (usedChunks !== null) {
			for (const { font } of boxes) {
				if (!usedChunks.has(font)) usedChunks.set(font, []);
			}
		}

		let start = 0;
		const fromDom: DomSegment[] = [];

		for (let index = 0; index < lengths.length; index += 1) {
			const length = lengths[index] ?? 0;
			const segment = text.slice(start, start + length);
			const id = fonts[index] ?? 0;
			const resolution = this.#resolution(id);
			const font = this.#selectResolved(id, resolution.font);
			const outIndex = out.length;
			const joined = JOINING.test(segment);

			this.#pushAdvances(segment, joined, out, resolution.ligatures);

			if (joined || resolution.domWidths) {
				const canvas = this.#context.measureText(segment).width;
				fromDom.push({
					font,
					segment,
					at: outIndex,
					joined,
					width: resolution.domWidths ? null : canvas,
				});
			}

			if (usedChunks !== null) {
				let list = usedChunks.get(font);
				if (list === undefined) {
					list = [];
					usedChunks.set(font, list);
				}
				list.push(segment);
			}
			start += length;
		}

		this.#fromDom(fromDom, out);

		this.#measured += lengths.length;
		this.#calls += 1;

		if (usedChunks !== null) {
			const used = new Map<string, string>();
			for (const [font, chunks] of usedChunks) {
				used.set(font, chunks.join(""));
			}
			for (const listener of this.#listeners) {
				listener(used);
			}
		}

		return Float32Array.from(out);
	}

	/** Push `segment`'s advances, or zero placeholders for the DOM to replace when its letters join. */
	#pushAdvances(
		segment: string,
		joined: boolean,
		out: number[],
		ligatures: readonly Ligature[],
	): void {
		if (!joined) {
			this.#advances(segment, out, ligatures);

			return;
		}

		const start = out.length;
		const scalars = countScalars(segment);
		out.length += scalars;
		out.fill(0, start, start + scalars);
	}

	/**
	 * Advances the DOM has to supply, in one layout pass.
	 *
	 * - In scripts whose letters join, a prefix of an Arabic word measured
	 *   alone ends in a final form, not the joined form the letter has in the
	 *   word, and canvas ignores a zero width joiner that would keep it
	 *   joined. The DOM places each grapheme by its glyph in context, so its
	 *   grapheme boxes give the advances.
	 * - Where canvas and DOM disagree on a font's size (see `#resolve`), the
	 *   DOM's width of the whole segment is the one layout must wrap by; the
	 *   canvas advances are scaled to it.
	 *
	 * `width` is the total the advances must sum to, or `null` to take the
	 * DOM's.
	 */
	#fromDom(segments: readonly DomSegment[], out: number[]): void {
		if (segments.length === 0) {
			return;
		}

		const document = this.#document;
		const host = document.createElement("div");
		host.setAttribute("aria-hidden", "true");
		host.style.cssText =
			"position:absolute;left:0;top:0;width:0;height:0;overflow:hidden;visibility:hidden;pointer-events:none";
		const spans = segments.map(({ font, segment }) => {
			const span = document.createElement("div");
			span.style.cssText =
				`font:${font};white-space:pre;width:max-content;font-kerning:normal;font-variant:normal;letter-spacing:0;word-spacing:0`;
			span.textContent = segment;
			host.append(span);
			return span;
		});
		document.body.append(host);
		const range = document.createRange();

		segments.forEach((entry, index) => {
			const span = spans[index];
			const node = span?.firstChild;

			if (span === undefined || node === null || node === undefined) {
				return;
			}

			const total = entry.width ?? span.getBoundingClientRect().width;

			if (entry.joined) {
				this.#joinedAdvances(entry, range, node, total, out);
			}

			scale(out, entry.at, countScalars(entry.segment), total);
		});

		host.remove();
	}

	/**
	 * Write the advances of a segment whose letters join, read from `node`,
	 * its laid-out text. Each edge is the width of the prefix that ends
	 * there, read in the word's context: a browser that rounds rectangles to
	 * whole pixels (WebKit) then misplaces an edge by under a pixel, rather
	 * than accumulating each grapheme's rounding.
	 */
	#joinedAdvances(
		{ segment, at }: DomSegment,
		range: Range,
		node: Node,
		total: number,
		out: number[],
	): void {
		let scalar = 0;
		let previous = 0;

		for (
			const { index: offset, segment: cluster } of this.#graphemes.segment(
				segment,
			)
		) {
			const end = offset + cluster.length;
			range.setStart(node, 0);
			range.setEnd(node, end);
			const edge = end === segment.length
				? total
				: range.getBoundingClientRect().width;
			out[at + scalar] = edge - previous;
			previous = edge;
			scalar += countScalars(cluster);
		}
	}

	/** The CSS of font `id`. */
	#css(id: number): string {
		const font = this.#fonts[id];

		if (font === undefined) {
			throw new Error(`canvist asked to measure unknown font ${id}`);
		}

		return font;
	}

	/**
	 * Read inline boxes AND resolve any unresolved fonts (face + ligatures)
	 * in ONE DOM append/layout/remove pass.
	 */
	#probeAndResolve(
		boxes: readonly { font: string; lineHeight: number | null }[],
		unresolvedIds: readonly number[],
	): [number, number][] {
		if (boxes.length === 0 && unresolvedIds.length === 0) {
			return [];
		}

		const document = this.#document;
		const host = document.createElement("div");
		host.setAttribute("aria-hidden", "true");
		host.style.cssText =
			"position:absolute;left:0;top:0;width:0;height:0;overflow:hidden;visibility:hidden;pointer-events:none";

		const rows = boxes.map(({ font, lineHeight }) => {
			const row = document.createElement("div");
			// Unitless, as the server-rendered CSS writes it: browsers round a
			// length and a multiple of the font size to layout units differently.
			row.style.cssText = `font:${font};line-height:${
				lineHeight ?? "normal"
			};white-space:pre;width:max-content;font-kerning:normal;font-variant:normal;letter-spacing:0;word-spacing:0`;
			const baseline = document.createElement("span");
			baseline.style.cssText = "display:inline-block;width:0;height:0";
			row.append(baseline, "x");
			host.append(row);
			return { row, baseline };
		});

		interface FaceProbe {
			readonly id: number;
			readonly css: string;
			readonly match: RegExpExecArray;
			readonly faceKey: string;
			readonly span: HTMLSpanElement;
		}
		const faceProbes: FaceProbe[] = [];
		const ligatureProbeRows = new Map<string, HTMLDivElement[]>();

		for (const id of unresolvedIds) {
			const css = this.#css(id);
			const match = /^(\S+ \S+ \S+px) (.+)$/.exec(css);
			if (match === null) {
				this.#resolved.set(id, { font: css, domWidths: false, ligatures: [] });
				continue;
			}
			const span = document.createElement("span");
			span.style.cssText =
				`white-space:pre;font:${css};font-kerning:normal;font-variant:normal;letter-spacing:0;word-spacing:0`;
			span.textContent = RESOLUTION_SAMPLE;
			host.append(span);

			const faceKey = atSize(css, LIGATURE_PROBE_PX);
			faceProbes.push({ id, css, match, faceKey, span });

			if (
				!this.#ligaturesByFace.has(faceKey) && !ligatureProbeRows.has(faceKey)
			) {
				const ligRows = LIGATURE_CANDIDATES.map((text) => {
					const row = document.createElement("div");
					row.style.cssText =
						`font:${faceKey};white-space:pre;width:max-content;font-kerning:normal;font-variant:normal;letter-spacing:0;word-spacing:0`;
					row.textContent = text;
					host.append(row);
					return row;
				});
				ligatureProbeRows.set(faceKey, ligRows);
			}
		}

		document.body.append(host);
		const range = document.createRange();

		const result = boxes.map(({ lineHeight }, index): [number, number] => {
			const { row, baseline } = rows[index] ?? rows[0]!;
			const rowRect = row.getBoundingClientRect();
			const top = rowRect.top;
			const base = baseline.getBoundingClientRect().bottom - top;

			if (lineHeight !== null) {
				return [base, rowRect.height - base];
			}

			range.selectNodeContents(row.lastChild ?? row);
			const content = range.getBoundingClientRect();
			return [base - (content.top - top), content.bottom - top - base];
		});

		for (const probe of faceProbes) {
			const domWidth = probe.span.getBoundingClientRect().width;
			const face = this.#matchCanvasFace(probe.css, probe.match, domWidth);
			let ligatures = this.#ligaturesByFace.get(probe.faceKey);
			if (ligatures === undefined) {
				const ligRows = ligatureProbeRows.get(probe.faceKey);
				ligatures = ligRows !== undefined
					? this.#readLigatures(face.font, ligRows, range)
					: [];
				this.#ligaturesByFace.set(probe.faceKey, ligatures);
			}
			this.#resolved.set(probe.id, { ...face, ligatures });
		}

		host.remove();

		return result;
	}

	/** Make font `id` current using its already-resolved canvas font string. */
	#selectResolved(id: number, font: string): string {
		if (font !== this.#font) {
			this.#context.font = font;
			this.#font = font;
			let singles = this.#singles.get(font);
			if (singles === undefined) {
				singles = new Map();
				this.#singles.set(font, singles);
			}
			this.#currentSingles = singles;
		}

		return this.#css(id);
	}

	/**
	 * Push one advance per scalar value of `segment`.
	 *
	 * A shaper adds a kerning pair's adjustment to the first glyph's advance,
	 * and the browser places carets and selection edges by those advances.
	 * So the edge after grapheme `k` is the width of the first `k + 1`
	 * graphemes less the next grapheme's own width, and the last edge is the
	 * whole segment's width: the advances sum to what `fillText` paints, and
	 * each edge sits where the DOM puts it. Inside a ligature the browser
	 * splits the glyph's width instead, so edges there follow `ligatures`.
	 */
	#advances(
		segment: string,
		out: number[],
		ligatures: readonly Ligature[],
	): void {
		const clusters = this.#clusters(segment);
		const edges: number[] = [];
		let end = 0;

		for (let index = 0; index < clusters.length; index += 1) {
			end += (clusters[index] ?? "").length;
			edges.push(this.#edge(segment, end, clusters[index + 1]));
		}

		if (ligatures.length > 0) {
			splitLigatures(clusters, edges, ligatures);
		}
		let previous = 0;

		for (let index = 0; index < clusters.length; index += 1) {
			const cluster = clusters[index]!;
			const edge = edges[index] ?? previous;
			out.push(edge - previous);
			previous = edge;

			if (cluster.length > 1) {
				for (let scalars = countScalars(cluster); scalars > 1; scalars -= 1) {
					out.push(0);
				}
			}
		}
	}

	#readLigatures(
		canvasFont: string,
		rows: readonly HTMLDivElement[],
		range: Range,
	): Ligature[] {
		this.#context.font = atSize(canvasFont, LIGATURE_PROBE_PX);
		this.#font = "";
		this.#currentSingles = undefined;
		const found: Ligature[] = [];

		LIGATURE_CANDIDATES.forEach((text, index) => {
			const node = rows[index]?.firstChild;

			if (node === null || node === undefined) {
				return;
			}

			const domWidth = rows[index]?.getBoundingClientRect().width ?? 0;
			const canvasWidth = this.#context.measureText(text).width;
			const edges: number[] = [];
			let ligated = false;

			for (let split = 1; split < text.length; split += 1) {
				range.setStart(node, 0);
				range.setEnd(node, split);
				const dom = range.getBoundingClientRect().width / domWidth;
				const canvas = (this.#context.measureText(text.slice(0, split + 1))
					.width - this.#context.measureText(text.charAt(split)).width) /
					canvasWidth;
				ligated ||= Math.abs(dom - canvas) > LIGATURE_TOLERANCE;
				edges.push(dom);
			}

			if (ligated && domWidth > 0 && canvasWidth > 0) {
				found.push({ text, edges });
			}
		});

		return found;
	}

	/**
	 * Where the caret edge after the cluster ending at `end` sits: the
	 * segment's whole width after the last cluster, otherwise the width up to
	 * and including `next` less `next` measured alone, so a kerning pair's
	 * adjustment stays with the first glyph.
	 */
	#edge(segment: string, end: number, next: string | undefined): number {
		if (next === undefined) {
			return this.#context.measureText(segment).width;
		}

		return this.#context.measureText(segment.slice(0, end + next.length))
			.width - this.#alone(next);
	}

	/** The grapheme clusters of `segment`. */
	#clusters(segment: string): string[] {
		if (isSimple(segment)) {
			const out = new Array<string>(segment.length);
			for (let i = 0; i < segment.length; i += 1) {
				out[i] = segment[i]!;
			}
			return out;
		}

		return Array.from(this.#graphemes.segment(segment), (part) => part.segment);
	}

	/** The width of `cluster` on its own in the current font, cached per font. */
	#alone(cluster: string): number {
		let singles = this.#currentSingles;
		if (singles === undefined) {
			singles = this.#singles.get(this.#font);
			if (singles === undefined) {
				singles = new Map();
				this.#singles.set(this.#font, singles);
			}
			this.#currentSingles = singles;
		}

		let width = singles.get(cluster);

		if (width === undefined) {
			width = this.#context.measureText(cluster).width;
			singles.set(cluster, width);
		}

		return width;
	}
}

/** How one layout font is drawn and measured. */
interface Resolution {
	/** The canvas `font` string that draws the DOM's face. */
	readonly font: string;
	/** Whether segment widths must come from the DOM. */
	readonly domWidths: boolean;
	/** The sequences the face draws as ligatures, and where the DOM puts carets inside them. */
	readonly ligatures: readonly Ligature[];
}

/**
 * A sequence a face draws as one glyph. Browsers place caret stops inside
 * a ligature at fractions of its width (in equal parts, unless the font
 * says otherwise), not where each letter's own advance would end.
 */
export interface Ligature {
	readonly text: string;
	/** Each inner caret edge, as a share of the ligature's width. */
	readonly edges: readonly number[];
}

/** A segment whose advances the DOM supplies, at `at` in the output. */
interface DomSegment {
	readonly font: string;
	readonly segment: string;
	readonly at: number;
	readonly joined: boolean;
	readonly width: number | null;
}

function ligatureMatchesAt(
	clusters: readonly string[],
	index: number,
	text: string,
): boolean {
	for (let offset = 0; offset < text.length; offset += 1) {
		if (clusters[index + offset] !== text[offset]) {
			return false;
		}
	}

	return true;
}

/** First ligature in `ligatures` matching `clusters` starting at `index`. */
function matchLigature(
	clusters: readonly string[],
	index: number,
	ligatures: readonly Ligature[],
): Ligature | undefined {
	for (let l = 0; l < ligatures.length; l += 1) {
		const candidate = ligatures[l]!;

		if (ligatureMatchesAt(clusters, index, candidate.text)) {
			return candidate;
		}
	}

	return undefined;
}

/**
 * Move the edges inside each ligature in `clusters` to where the DOM puts
 * them: at the ligature's fractions of the width between its outer edges,
 * which stay where the canvas measured them.
 */
export function splitLigatures(
	clusters: readonly string[],
	edges: number[],
	ligatures: readonly Ligature[],
): void {
	if (ligatures.length === 0) {
		return;
	}

	for (let index = 0; index < clusters.length;) {
		const matched = matchLigature(clusters, index, ligatures);

		if (matched === undefined) {
			index += 1;
			continue;
		}

		const start = index === 0 ? 0 : edges[index - 1] ?? 0;
		const last = index + matched.text.length - 1;
		const width = (edges[last] ?? start) - start;

		for (let offset = 0; offset < matched.edges.length; offset += 1) {
			edges[index + offset] = start + matched.edges[offset]! * width;
		}

		index = last + 1;
	}
}

/** `font` (a CSS `font` shorthand) at `size` CSS px. */
function atSize(font: string, size: number): string {
	return font.replace(/^(\S+ \S+ )\S+px/, `$1${size}px`);
}

/** Scale `count` advances from `at` so they sum to `total`. */
function scale(out: number[], at: number, count: number, total: number): void {
	let sum = 0;

	for (let index = at; index < at + count; index += 1) {
		sum += out[index] ?? 0;
	}

	if (sum <= 0) {
		return;
	}

	const factor = total / sum;

	for (let index = at; index < at + count; index += 1) {
		out[index] = (out[index] ?? 0) * factor;
	}
}

/** The families of a CSS `font-family` list, splitting on commas outside quotes. */
export function splitFamilies(list: string): string[] {
	const families: string[] = [];
	let current = "";
	let quote: string | null = null;

	for (const character of list) {
		if (quote === null && character === ",") {
			families.push(current.trim());
			current = "";

			continue;
		}

		current += character;

		if (quote !== null) {
			quote = character === quote ? null : quote;
		} else if (character === '"' || character === "'") {
			quote = character;
		}
	}

	families.push(current.trim());

	return families.filter((family) => family !== "");
}

/** Whether every code unit of `text` is its own grapheme cluster. */
function isSimple(text: string): boolean {
	for (let index = 0; index < text.length; index += 1) {
		if (text.charCodeAt(index) >= SIMPLE_TEXT_LIMIT) {
			return false;
		}
	}

	return true;
}

/** The number of Unicode scalar values in `text`. */
function countScalars(text: string): number {
	let count = 0;

	for (const _ of text) {
		count += 1;
	}

	return count;
}
