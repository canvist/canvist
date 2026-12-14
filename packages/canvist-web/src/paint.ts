/** Batched Canvas2D command buffer executor. @module */
import type { HostPainter } from "../wasm/canvist_web.js";

export const OP_CLEAR_ALL = 0;
export const OP_SCROLL_BLIT = 1;
export const OP_CLIP_BEGIN = 2;
export const OP_CLIP_END = 3;
export const OP_RECT = 4;
export const OP_TEXT = 5;
export const OP_SQUIGGLE = 6;
export const OP_STROKE = 7;
export const OP_CHECKBOX = 8;

const CHECKBOX_BORDER = "#8a8580";
const CHECKBOX_FILL = "#2e2b29";
const CHECKBOX_RADIUS = 3;
const SQUIGGLE_AMP = 1.5;
const SQUIGGLE_WAVE = 4.0;

export class CanvasPainter implements HostPainter {
	readonly #canvas: HTMLCanvasElement;
	readonly #ctx: CanvasRenderingContext2D;
	readonly #paintFont: (id: number) => string;
	readonly #fonts: (string | undefined)[] = [];
	readonly #colors = new Map<number, string>();
	#w = 0;
	#h = 0;
	#scale = 1;
	#pw = 0;
	#ph = 0;
	#fontId = -1;
	#fill = -1;
	#spacing = Number.NaN;
	#rtl = -1;

	constructor(canvas: HTMLCanvasElement, paintFont: (id: number) => string) {
		const ctx = canvas.getContext("2d", { alpha: false });
		if (ctx === null) throw new Error("the canvas has no 2D context");
		this.#canvas = canvas;
		this.#ctx = ctx;
		this.#paintFont = paintFont;
		this.#reset();
	}

	resize(w: number, h: number, scale: number, pw: number, ph: number): void {
		if (pw !== this.#pw || ph !== this.#ph) {
			this.#canvas.width = pw;
			this.#canvas.height = ph;
		}

		this.#w = w;
		this.#h = h;
		this.#scale = scale;
		this.#pw = pw;
		this.#ph = ph;
		this.#reset();
	}

	forgetFonts(): void {
		this.#fonts.length = 0;
		this.#fontId = -1;
	}

	paint(ops: Float32Array, colors: Uint32Array, text: string): void {
		let saved: [number, number, number, number] | undefined;

		for (let i = 0; i < ops.length;) {
			switch (ops[i++]!) {
				case OP_CLEAR_ALL:
					this.#fillSurface(colors[ops[i++]!] ?? 0);
					break;
				case OP_SCROLL_BLIT:
					this.#blit(ops[i++]!, ops[i++]!, ops[i++]!);
					break;
				case OP_CLIP_BEGIN:
					saved = [this.#fontId, this.#fill, this.#spacing, this.#rtl];
					i = this.#beginClip(ops, i, colors);
					break;
				case OP_CLIP_END:
					this.#ctx.restore();
					if (saved) {
						[this.#fontId, this.#fill, this.#spacing, this.#rtl] = saved;
					}
					break;
				case OP_RECT:
					this.#setFill(colors[ops[i + 5]!] ?? 0);
					this.#fillRect(
						ops[i]!,
						ops[i + 1]!,
						ops[i + 2]!,
						ops[i + 3]!,
						ops[i + 4]!,
					);
					i += 6;
					break;
				case OP_TEXT:
					this.#drawText(ops, i, colors, text);
					i += 8;
					break;
				case OP_SQUIGGLE:
					this.#drawSquiggle(
						ops[i]!,
						ops[i + 1]!,
						ops[i + 2]!,
						ops[i + 3]!,
						colors[ops[i + 4]!] ?? 0,
					);
					i += 5;
					break;
				case OP_STROKE:
					i = this.#drawStroke(ops, i, colors);
					break;
				case OP_CHECKBOX:
					this.#drawCheckbox(
						ops[i]!,
						ops[i + 1]!,
						ops[i + 2]!,
						ops[i + 3]!,
						ops[i + 4]! !== 0,
					);
					i += 5;
					break;
				default:
					return;
			}
		}
	}

	#reset(): void {
		const ctx = this.#ctx;
		ctx.fontKerning = "normal";
		ctx.fontVariantCaps = "normal";
		ctx.textRendering = "auto";
		ctx.wordSpacing = "0px";
		ctx.textAlign = "left";
		ctx.textBaseline = "alphabetic";
		ctx.setTransform(this.#scale, 0, 0, this.#scale, 0, 0);
		this.#fontId = -1;
		this.#fill = -1;
		this.#spacing = Number.NaN;
		this.#rtl = -1;
	}

	#blit(srcY: number, dstY: number, copyH: number): void {
		const ctx = this.#ctx;
		ctx.setTransform(1, 0, 0, 1, 0, 0);
		ctx.drawImage(
			this.#canvas,
			0,
			srcY,
			this.#pw,
			copyH,
			0,
			dstY,
			this.#pw,
			copyH,
		);
		ctx.setTransform(this.#scale, 0, 0, this.#scale, 0, 0);
	}

	#beginClip(ops: Float32Array, i: number, colors: Uint32Array): number {
		const ctx = this.#ctx;
		const count = ops[i++]!;
		ctx.save();
		ctx.beginPath();

		for (let n = 0; n < count; n += 1) {
			ctx.rect(ops[i++]!, ops[i++]!, ops[i++]!, ops[i++]!);
		}

		ctx.clip();
		this.#fillSurface(colors[ops[i++]!] ?? 0);

		return i;
	}

	#fillSurface(color: number): void {
		this.#setFill(color);
		this.#ctx.fillRect(
			0,
			0,
			Math.max(this.#w, this.#pw / this.#scale),
			Math.max(this.#h, this.#ph / this.#scale),
		);
	}

	#drawText(
		ops: Float32Array,
		i: number,
		colors: Uint32Array,
		text: string,
	): void {
		const fontId = ops[i]!;
		const spacing = ops[i + 4]!;
		const rtl = ops[i + 5]!;
		const start = ops[i + 6]!;
		const len = ops[i + 7]!;
		const ctx = this.#ctx;

		if (fontId !== this.#fontId) {
			ctx.font = this.#fonts[fontId] ??= this.#paintFont(fontId);
			this.#fontId = fontId;
		}

		if (spacing !== this.#spacing) {
			ctx.letterSpacing = spacing === 0 ? "0px" : `${num(spacing)}px`;
			this.#spacing = spacing;
		}

		if (rtl !== this.#rtl) {
			ctx.direction = rtl !== 0 ? "rtl" : "ltr";
			this.#rtl = rtl;
		}

		this.#setFill(colors[ops[i + 1]!] ?? 0);
		const slice = start === 0 && len === text.length
			? text
			: text.slice(start, start + len);
		ctx.fillText(slice, ops[i + 2]!, ops[i + 3]!);
	}

	#drawSquiggle(
		x: number,
		y: number,
		w: number,
		thickness: number,
		color: number,
	): void {
		const amp = thickness * SQUIGGLE_AMP;
		const halfWave = (amp * SQUIGGLE_WAVE) / 2;
		const ctx = this.#ctx;
		ctx.beginPath();
		ctx.moveTo(x, y);

		for (let pos = 0, up = true; pos < w; up = !up) {
			const step = Math.min(halfWave, w - pos);
			ctx.quadraticCurveTo(
				x + pos + step / 2,
				y + (up ? -amp : amp),
				x + pos + step,
				y,
			);
			pos += step;
		}

		ctx.strokeStyle = this.#colorCss(color);
		ctx.lineWidth = thickness;
		ctx.stroke();
	}

	#drawStroke(ops: Float32Array, i: number, colors: Uint32Array): number {
		const width = ops[i++]!;
		const color = colors[ops[i++]!] ?? 0;
		const pairs = ops[i++]!;
		const ctx = this.#ctx;
		ctx.beginPath();

		for (let n = 0; n < pairs; n += 1) {
			const x = ops[i++]!;
			const y = ops[i++]!;
			if (n === 0) ctx.moveTo(x, y);
			ctx.lineTo(x, y);
		}

		ctx.strokeStyle = this.#colorCss(color);
		ctx.lineWidth = width;
		ctx.lineCap = "round";
		ctx.lineJoin = "round";
		ctx.stroke();

		return i;
	}

	#drawCheckbox(
		x: number,
		y: number,
		w: number,
		h: number,
		checked: boolean,
	): void {
		const ctx = this.#ctx;
		this.#fill = -1;

		if (checked) {
			ctx.fillStyle = CHECKBOX_FILL;
			this.#fillRect(x, y, w, h, CHECKBOX_RADIUS);
		}

		ctx.strokeStyle = CHECKBOX_BORDER;
		ctx.lineWidth = 1;
		this.#roundedPath(x + 0.5, y + 0.5, w - 1, h - 1, CHECKBOX_RADIUS - 0.5);
		ctx.stroke();
	}

	#fillRect(x: number, y: number, w: number, h: number, radius: number): void {
		if (radius <= 0) {
			this.#ctx.fillRect(x, y, w, h);

			return;
		}

		this.#roundedPath(x, y, w, h, radius);
		this.#ctx.fill();
	}

	#roundedPath(
		x: number,
		y: number,
		w: number,
		h: number,
		radius: number,
	): void {
		const r = Math.max(0, Math.min(radius, w / 2, h / 2));
		const ctx = this.#ctx;
		ctx.beginPath();

		if (typeof ctx.roundRect === "function") {
			ctx.roundRect(x, y, w, h, r);

			return;
		}

		const right = x + w;
		const bottom = y + h;
		ctx.moveTo(x + r, y);
		ctx.arcTo(right, y, right, bottom, r);
		ctx.arcTo(right, bottom, x, bottom, r);
		ctx.arcTo(x, bottom, x, y, r);
		ctx.arcTo(x, y, right, y, r);
		ctx.closePath();
	}

	#setFill(color: number): void {
		if (color === this.#fill) return;
		this.#ctx.fillStyle = this.#colorCss(color);
		this.#fill = color;
	}

	#colorCss(packed: number): string {
		let css = this.#colors.get(packed);
		if (css !== undefined) return css;
		const r = (packed >>> 24) & 0xff;
		const g = (packed >>> 16) & 0xff;
		const b = (packed >>> 8) & 0xff;
		const a = packed & 0xff;
		css = a === 0xff
			? `#${hex(r)}${hex(g)}${hex(b)}`
			: `rgba(${r},${g},${b},${num(a / 255)})`;
		this.#colors.set(packed, css);

		return css;
	}
}

function hex(value: number): string {
	return value.toString(16).padStart(2, "0");
}

function num(value: number): string {
	return Number(value.toFixed(4)).toString();
}
