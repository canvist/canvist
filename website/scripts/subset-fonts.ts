/**
 * Subsets the variable fonts to the characters and the weight range the site
 * uses, so the font on the critical path is as small as it can be. Narrowing
 * an axis drops the variation data for the weights outside it.
 *
 *   deno run --allow-read --allow-write --allow-env scripts/subset-fonts.ts
 *
 * Re-run when copy needs a character outside CHARACTERS; the output is
 * committed in src/fonts/.
 */
import { Buffer } from "node:buffer";
import subsetFont from "subset-font";

const ASCII = Array.from(
	{ length: 95 },
	(_, index) => String.fromCharCode(32 + index),
).join("");
/**
 * Typography the copy uses beyond ASCII. U+00A0 is there because the copy
 * keeps words together with no-break spaces, which would otherwise come from
 * a fallback font. (U+2011, the no-break hyphen, isn't in either face, so
 * compounds are kept whole with a wrapper instead.)
 */
const EXTRA = "–—‘’“”…·•µ×éè\u00a0";
const CHARACTERS = ASCII + EXTRA;
/**
 * Symbols the docs show in code (the typography extension's input rules),
 * so a table of them doesn't fall back to another mono font. Like the box
 * drawing they live in their own file, which only a page that sets them in
 * code downloads (and preloads). ≠ ℠ → ⌘ ⇧ ⌥ ⌃ aren't in Geist Mono; the
 * docs draw them with CSS (see enhance-html.ts).
 */
export const MONO_SYMBOLS = "©®™±«»½¼¾²³‹›↑↓";
/**
 * Box drawing (U+2500–257F) and the small triangles, for the docs' ASCII
 * diagrams. They live in their own file: `docs.css` declares it with a
 * `unicode-range`, so only a page that draws a box downloads it.
 */
const BOX = Array.from(
	{ length: 0x80 },
	(_, index) => String.fromCharCode(0x2500 + index),
).join("") + "▲▶▸►▼◀◂◄";

const FONTS = [
	{
		from:
			"node_modules/@fontsource-variable/bricolage-grotesque/files/bricolage-grotesque-latin-opsz-normal.woff2",
		to: "src/fonts/bricolage-grotesque-subset.woff2",
		characters: CHARACTERS,
		// The lightest weight the site sets is 400 (`grep -r font-weight src`),
		// and pinning `opsz` to display optical size drops half the glyph deltas.
		axes: { wght: { min: 400, max: 800 }, opsz: 36 },
	},
	{
		from:
			"node_modules/@fontsource-variable/geist-mono/files/geist-mono-latin-wght-normal.woff2",
		to: "src/fonts/geist-mono-subset.woff2",
		characters: CHARACTERS,
		// Code and measurements use 400 to 650.
		axes: { wght: { min: 400, max: 700 } },
	},
	{
		from:
			"node_modules/@fontsource-variable/geist-mono/files/geist-mono-latin-wght-normal.woff2",
		to: "src/fonts/geist-mono-symbols.woff2",
		characters: MONO_SYMBOLS,
		axes: { wght: { min: 400, max: 700 } },
	},
	{
		from:
			"node_modules/@fontsource-variable/geist-mono/files/geist-mono-symbols2-wght-normal.woff2",
		to: "src/fonts/geist-mono-box.woff2",
		characters: BOX,
		axes: { wght: { min: 400, max: 700 } },
	},
];

const root = new URL("..", import.meta.url);

for (const font of FONTS) {
	// subset-font sniffs the format with Buffer methods, so hand it a Buffer.
	const source = Buffer.from(await Deno.readFile(new URL(font.from, root)));
	const subset = await subsetFont(source, font.characters, {
		targetFormat: "woff2",
		variationAxes: font.axes,
	});
	await Deno.writeFile(new URL(font.to, root), subset);
	console.log(`${font.to}: ${source.byteLength} → ${subset.byteLength} bytes`);
}
