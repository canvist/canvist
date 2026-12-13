/**
 * Build-time touches to the rendered markdown, so the article needs no
 * script for them: heading anchors, scrollable table regions, and a frame
 * around each code block for the copy button to sit in, search weights, and
 * short inline code that never breaks.
 *
 * The input is the HTML the markdown pipeline emits, whose shapes are fixed:
 * headings carry one `id`, and tables and `<pre>` blocks never nest.
 */

import { copyTarget } from "./code-name.ts";

const HEADING = /<h([2-4]) id="([^"]+)">([\s\S]*?)<\/h\1>/g;

/**
 * The anchor has no text node (CSS draws the `#`), so search indexes and
 * section titles read the heading alone. It sits beside the heading, not in
 * it, so a heading's accessible name is its title said once ("Link to"
 * inside the heading made every rotor entry read the title twice). The
 * wrapper carries the heading's type, and the heading flows inline in it,
 * so the `#` still follows the last word.
 */
function anchorHeading(
	_match: string,
	level: string,
	id: string,
	inner: string,
): string {
	const name = inner.replace(/<[^>]*>/g, "").replace(/"/g, "&quot;").trim();
	const anchor =
		`<a class="docs-anchor" href="#${id}" aria-label="Link to section: ${name}"></a>`;
	return `<div class="docs-h docs-h--${level}"><h${level} id="${id}">${inner}</h${level}>${anchor}</div>`;
}

/**
 * A cell reads as a measurement when it starts with a number, after an
 * optional comparison: "0.29 µs", "< 100 µs", "≥ 99% / ≥ 85%", "1,000 of
 * 1,000". Markup and footnote markers don't count.
 */
const MEASUREMENT = /^[<>≤≥~≈±+−-]?\s*\d/;

/**
 * Cells that stand in for a number without being one ("Custom" on an
 * Enterprise row, a dash): they neither make a column numeric nor stop it.
 */
const NEUTRAL =
	/^(?:|[—–-]|n\/a|none|custom|negotiated|unlimited|contact us)$/i;

/** The text a reader sees in a cell. */
function cellText(cell: string): string {
	return cell.replace(/<[^>]*>/g, "")
		.replace(/&(?:lt|#x3c|#60);/gi, "<")
		.replace(/&(?:gt|#x3e|#62);/gi, ">")
		.replace(/&(?:nbsp|#160|#xa0);/gi, " ")
		.trim();
}

/**
 * Columns of measurements line up on their units: a column whose body cells
 * are (nearly) all numbers is right-aligned, header included. Markdown's own
 * alignment, if a table sets one, is left alone.
 */
function alignNumbers(table: string): string {
	const rows = [...table.matchAll(/<tr>([\s\S]*?)<\/tr>/g)].map((row) =>
		row[1] ?? ""
	);
	const body = rows.slice(1).map((row) =>
		[...row.matchAll(/<td(?:\s[^>]*)?>([\s\S]*?)<\/td>/g)].map((cell) =>
			cellText(cell[1] ?? "")
		)
	);
	const columns = Math.max(0, ...body.map((cells) => cells.length));
	const numeric = new Set<number>();
	for (let column = 1; column < columns; column++) {
		const cells = body.map((cells) => cells[column] ?? "").filter((text) =>
			!NEUTRAL.test(text)
		);
		const numbers = cells.filter((text) => MEASUREMENT.test(text)).length;
		if (numbers >= 2 && numbers / cells.length >= 0.8) numeric.add(column);
	}
	if (numeric.size === 0) return table;
	return table.replace(/<tr>([\s\S]*?)<\/tr>/g, (_row, inner: string) => {
		let column = -1;
		const cells = inner.replace(
			/<(t[hd])(\s[^>]*)?>([\s\S]*?)<\/\1>/g,
			(cell, name: string, attributes: string | undefined, content: string) => {
				column += 1;
				if (
					!numeric.has(column) || /\b(?:align|style)=/.test(attributes ?? "")
				) return cell;
				// A figure stays on one line ("< 50 ms / < 50 ms"); a note in
				// the same column ("no crash, …") still wraps.
				const figure = name === "td" && MEASUREMENT.test(cellText(content));
				const classes = figure ? "docs-num docs-fig" : "docs-num";
				return `<${name} class="${classes}"${
					attributes ?? ""
				}>${content}</${name}>`;
			},
		);
		return `<tr>${cells}</tr>`;
	});
}

/**
 * A first column this long ("Apply one keystroke in a 100,000-block
 * document") would squeeze into a tall, narrow stack on a phone, so its
 * table keeps the column readable and scrolls instead. Short keys ("Hobby")
 * let the table fit.
 */
export const LONG_KEY = 22;

/** The longest first cell of any row, in visible characters. */
function longestKey(table: string): number {
	let longest = 0;
	for (const [, row] of table.matchAll(/<tr>([\s\S]*?)<\/tr>/g)) {
		const first = /<t[hd](?:\s[^>]*)?>([\s\S]*?)<\/t[hd]>/.exec(row ?? "");
		longest = Math.max(longest, cellText(first?.[1] ?? "").length);
	}
	return longest;
}

/** Wide tables scroll inside their own focusable region, never the page. */
function wrapTables(html: string): string {
	// Each region is named for the section it sits in, so a list of regions
	// tells them apart: "Table: Commands", "Table: Commands (2)".
	const seen = new Map<string, number>();
	return html.replace(
		/<table>[\s\S]*?<\/table>/g,
		(table, offset: number) => {
			const before = html.slice(0, offset);
			const headings = [
				...before.matchAll(/<h[1-4][^>]*>([\s\S]*?)<\/h[1-4]>/g),
			];
			const section = headings.at(-1)?.[1]?.replace(/<[^>]*>/g, "").trim();
			const base = section
				? `Table: ${section.replace(/"/g, "&quot;")}`
				: "Table";
			const count = (seen.get(base) ?? 0) + 1;
			seen.set(base, count);
			const label = count === 1 ? base : `${base} (${count})`;
			const classes = longestKey(table) >= LONG_KEY
				? "docs-table docs-table--long-key"
				: "docs-table";
			return `<div class="${classes}" role="region" aria-label="${label}" tabindex="0">${
				alignNumbers(table)
			}</div>`;
		},
	);
}

/** Box-drawing characters: a block that draws a diagram needs tight lines. */
export const BOX_DRAWING = /[\u2500-\u257F]/;

/** The text a `<pre>` shows, one string per line. */
function preLines(pre: string): string[] {
	return pre
		.replace(/<\/span>\s*<span class="line">/g, "\n")
		.replace(/<[^>]*>/g, "")
		.replace(/&lt;/g, "<")
		.replace(/&gt;/g, ">")
		.replace(/&quot;/g, '"')
		.replace(/&#x27;|&#39;/g, "'")
		.replace(/&amp;/g, "&")
		.split("\n");
}

/**
 * A box diagram is a picture made of characters, so a screen reader would
 * spell out ┌───│. Its `<pre>` becomes an image named by what it draws: each
 * band between rules, top to bottom, as "first line: the rest". The `<pre>`
 * keeps its text, so Copy still copies the drawing.
 */
export function diagramText(pre: string): string {
	const bands: string[][] = [[]];
	for (const line of preLines(pre)) {
		const trimmed = line.trim();
		if (/^[┌├└╞╘╒]/.test(trimmed)) {
			if ((bands.at(-1) ?? []).length > 0) bands.push([]);
			continue;
		}
		const text = trimmed.replace(/^[│║]|[│║]$/g, "").trim();
		if (text !== "") bands.at(-1)?.push(text.replace(/\s+·\s+/g, ", "));
	}
	const items = bands.filter((band) => band.length > 0).map((
		[title, ...rest],
	) => rest.length > 0 ? `${title}: ${rest.join(", ")}` : `${title}`);
	return items.length > 0
		? `Diagram, top to bottom. ${
			items.map((item) => item.replace(/[.:]$/, "")).join(". ")
		}.`
		: "Diagram";
}

function describeDiagram(pre: string): string {
	const label = diagramText(pre).replace(/&/g, "&amp;").replace(/"/g, "&quot;")
		.replace(/</g, "&lt;");
	return pre.replace(/^<pre\b/, `<pre role="img" aria-label="${label}"`);
}

/** The name a code block's header shows for its language. */
const LANGUAGES: Record<string, string> = {
	bash: "Shell",
	dart: "Dart",
	groovy: "Groovy",
	html: "HTML",
	json: "JSON",
	kotlin: "Kotlin",
	markdown: "Markdown",
	ruby: "Ruby",
	rust: "Rust",
	sh: "Shell",
	swift: "Swift",
	ts: "TypeScript",
	tsx: "TSX",
	vue: "Vue",
	xml: "XML",
	yaml: "YAML",
};

/**
 * Each block gets a header row: its language on the left, and build-time Copy
 * (and Run, for live samples) buttons on the right, so no script has to create
 * buttons on page load and nothing ever shifts. Without JS, `.docs-code__actions`
 * stays hidden via `html:not(.docs-js)`.
 */
function frameCode(html: string): string {
	return html.replace(
		/<pre class="astro-code[\s\S]*?<\/pre>/g,
		(source) => {
			const diagram = BOX_DRAWING.test(source);
			const pre = diagram ? describeDiagram(source) : source;
			const language = /data-language="([^"]*)"/.exec(pre)?.[1] ?? "";
			const baseLanguage = language.split(",")[0] ?? language;
			const name = diagram ? "Diagram" : (LANGUAGES[baseLanguage] ?? "");
			const live = /data-live="(?:server|browser)"/.test(pre);
			const copyButton =
				`<button type="button" class="docs-copy" data-copy-button data-copy-status="[data-docs-announce]"><span class="docs-copy__word"><span data-copy-word>Copy</span><span aria-hidden="true">Selected</span></span><span class="visually-hidden"> ${
					copyTarget(name)
				}</span></button>`;
			const runButton = live
				? `<button type="button" class="docs-run"><span>Run</span><span class="visually-hidden"> this sample, and edit it live</span></button>`
				: "";
			const head =
				`<div class="docs-code__head" data-pagefind-ignore><span class="docs-code__lang" aria-hidden="true">${name}</span><div class="docs-code__actions">${copyButton}${runButton}</div></div>`;
			// Search ranks code low, so a word in a sample doesn't outrank the
			// page that explains it, and excerpts favour prose over markup.
			return `<div class="${
				diagram ? "docs-code docs-code--diagram" : "docs-code"
			}" data-pagefind-weight="0.2">${head}${pre}</div>`;
		},
	);
}

/** Hyphenated words ("TipTap-compatible", "server-rendered"). */
const COMPOUND = /[\p{L}\p{N}]+(?:-[\p{L}\p{N}]+)+/gu;

/**
 * Wraps each hyphenated word in the text of `inner` so it never breaks at
 * its hyphen. Markup and text inside `<code>` are left alone (code has its
 * own wrapping rules).
 */
function keepCompoundsIn(inner: string): string {
	let code = 0;
	return inner.split(/(<[^>]*>)/).map((part) => {
		if (part.startsWith("<")) {
			if (/^<code[\s>]/.test(part)) code += 1;
			else if (part === "</code>") code -= 1;
			return part;
		}
		return code > 0 ? part : part.replace(
			COMPOUND,
			(word) => `<span class="docs-nw">${word}</span>`,
		);
	}).join("");
}

/**
 * Plain text (a heading's text for the "On this page" list) as HTML, with
 * each hyphenated word kept whole, like the heading it links to.
 */
export function keepCompoundsInText(text: string): string {
	const escaped = text
		.replaceAll("&", "&amp;")
		.replaceAll("<", "&lt;")
		.replaceAll(">", "&gt;");
	return keepCompoundsIn(escaped);
}

/**
 * A heading never breaks at a hyphen ("Server-" / "side rendering",
 * "TipTap-" / "compatible JSON"): each hyphenated word in an h1 to h3 is
 * kept whole, and so is each one in a link's text, which reads as one name.
 * (The subset fonts have no non-breaking hyphen, so the word is wrapped
 * instead.) Prose outside links keeps its ordinary breaks.
 */
export function keepCompoundsWhole(html: string): string {
	return html.split(/(<pre[\s\S]*?<\/pre>)/).map((part) =>
		part.startsWith("<pre") ? part : part
			.replace(
				/<h([1-3])(\s[^>]*)?>([\s\S]*?)<\/h\1>/g,
				(
					_match,
					level: string,
					attributes: string | undefined,
					inner: string,
				) =>
					`<h${level}${attributes ?? ""}>${keepCompoundsIn(inner)}</h${level}>`,
			)
			.replace(
				/<a(\s[^>]*)?>([\s\S]*?)<\/a>/g,
				(_match, attributes: string | undefined, inner: string) =>
					// A link inside a heading was kept whole with the heading.
					`<a${attributes ?? ""}>${
						inner.includes("docs-nw") ? inner : keepCompoundsIn(inner)
					}</a>`,
			)
	).join("");
}

/** The longest hyphenated word body text keeps whole; longer ones may break. */
const MAX_PROSE_COMPOUND = 18;

/** A short link: three words or fewer, short enough to fit any line. */
const MAX_SHORT_LINK_WORDS = 3;
const MAX_SHORT_LINK_LENGTH = 24;

/**
 * Body text follows the same rules as headings and links: a hyphenated word
 * of up to 18 characters ("find-in-page", "single-document") moves to the next
 * line whole instead of leaving "find-in-" behind, and a short link (three
 * words or fewer, such as "canvist Cloud Sync") never splits across lines.
 * Text in code, in links and in words already kept whole is left alone, and
 * so are links with a class of their own (anchors, pager and the like).
 */
export function keepProseWhole(html: string): string {
	return html.split(/(<pre[\s\S]*?<\/pre>)/).map((part) => {
		if (part.startsWith("<pre")) return part;
		const linked = part.replace(
			/<a(\s[^>]*)?>([\s\S]*?)<\/a>/g,
			(match, attributes: string | undefined, inner: string) => {
				if ((attributes ?? "").includes("class=")) return match;
				const text = inner.replace(/<[^>]*>/g, "").replace(/&[^;]+;/g, "x")
					.trim();
				const words = text.split(/\s+/).filter((word) => word !== "");
				if (
					words.length === 0 || words.length > MAX_SHORT_LINK_WORDS ||
					text.length > MAX_SHORT_LINK_LENGTH
				) return match;
				return `<a class="docs-link-nw"${attributes ?? ""}>${inner}</a>`;
			},
		);
		// Depth of markup whose text is already handled: code, links, and
		// words kept whole earlier.
		let skip = 0;
		const opens: boolean[] = [];
		return linked.split(/(<[^>]*>)/).map((piece) => {
			if (piece.startsWith("</")) {
				if (/^<\/(code|a|span)>/.test(piece)) {
					if (opens.pop()) skip -= 1;
				}
				return piece;
			}
			if (piece.startsWith("<")) {
				const opening = /^<(code|a|span)[\s>]/.exec(piece);
				if (opening !== null && !piece.endsWith("/>")) {
					const skips = opening[1] !== "span" || piece.includes("docs-nw");
					opens.push(skips);
					if (skips) skip += 1;
				}
				return piece;
			}
			return skip > 0 ? piece : piece.replace(
				COMPOUND,
				(word) =>
					word.length <= MAX_PROSE_COMPOUND
						? `<span class="docs-nw">${word}</span>`
						: word,
			);
		}).join("");
	}).join("");
}

/** A page's own title outranks any heading or word inside another page. */
function weightTitle(html: string): string {
	return html.replace(/<h1(?=[\s>])/, '<h1 data-pagefind-weight="10"');
}

/**
 * The book's readme opens with the lockup as its only heading, as a light and
 * a dark image. The page draws it instead from the header's inline lockup
 * (`<use>`), which takes the theme's colours, so no image is fetched; the
 * heading itself says what the page is.
 */
function nameBrandTitle(html: string): string {
	return html.replace(
		/<h1 class="brand-title">([\s\S]*?)<\/h1>/,
		() =>
			`<h1 class="brand-title"><svg class="brand-title__mark" viewBox="0 0 240.1 64" aria-hidden="true" focusable="false"><use href="#canvist-lockup"></use></svg><span class="visually-hidden">canvist documentation</span></h1>`,
	);
}

/** Inline code this short (an identifier, a key, a flag) never splits across lines. */
export const SHORT_CODE = 24;

/** The characters a reader sees in a run of escaped HTML. */
function visibleLength(inner: string): number {
	return inner.replace(/<[^>]*>/g, "").replace(
		/&(?:#\d+|#x[\da-f]+|\w+);/gi,
		"x",
	).length;
}

/**
 * Short inline code gets a class that keeps it on one line, so `[ ]` or
 * `Mod-Alt-6` never breaks in the middle on a phone; longer code keeps
 * wrapping anywhere, so it can't push the page sideways. Code blocks are left
 * alone.
 */
function keepShortCodeWhole(html: string): string {
	return html.split(/(<pre[\s\S]*?<\/pre>)/).map((part) =>
		part.startsWith("<pre")
			? part
			: part.replace(/<code>([\s\S]*?)<\/code>/g, (_match, inner: string) =>
				visibleLength(inner) <= SHORT_CODE
					? `<code class="docs-nw">${inner}</code>`
					: `<code>${breakAtSeparators(inner)}</code>`)
	).join("");
}

/**
 * Long inline code (a path, a long identifier) may break after a `/` or a
 * `_`, so a phone breaks it between its parts rather than at any letter, and
 * the last part keeps the punctuation after it ("…_bg.wasm." never leaves
 * its full stop alone on a line). Only text is touched, never markup.
 */
export function breakAtSeparators(inner: string): string {
	return inner.split(/(<[^>]*>)/).map((part) =>
		part.startsWith("<") ? part : part.replace(/([/_])(?=[^\s/_])/g, "$1<wbr>")
	).join("");
}

/**
 * Symbols neither face has. Each is drawn by CSS (a mask of the shape, in
 * the text colour) over the real character, which stays in the page for
 * copying, search, and screen readers; a fallback font never shows.
 */
export const GLYPHS: Readonly<Record<string, string>> = {
	"→": "rarr",
	"←": "larr",
	"↔": "harr",
	"↑": "uarr",
	"↓": "darr",
	"≤": "le",
	"≥": "ge",
	"≠": "ne",
	"℠": "sm",
	"−": "minus",
	"▸": "tri",
	"›": "rsaquo",
};
const GLYPH = new RegExp(`[${Object.keys(GLYPHS).join("")}]`, "g");

/**
 * Symbols in code blocks that Geist Mono lacks. A code block is otherwise
 * left exactly as written, so each is drawn one mono cell wide (0.6em) and
 * the columns of a diagram or an aligned comment stay where they were.
 */
export const CELL_GLYPHS: Readonly<Record<string, string>> = {
	"→": "rarr",
	"⌘": "cmd",
	"⇧": "shift",
	"⌥": "opt",
	"⌃": "ctrl",
};
const CELL_GLYPH = new RegExp(`[${Object.keys(CELL_GLYPHS).join("")}]`, "g");

/** Draws the symbols Geist Mono lacks inside a code block (see CELL_GLYPHS). */
function drawCellGlyphs(text: string): string {
	return text.replace(
		CELL_GLYPH,
		(glyph) =>
			`<span class="docs-glyph docs-glyph--cell docs-glyph--${
				CELL_GLYPHS[glyph]
			}">${glyph}</span>`,
	);
}

/**
 * Whether code on the page sets one of the symbols in Geist Mono's own lazy
 * file (`geist-mono-symbols.woff2`, see docs.css), which the page then
 * preloads, as `font-display: optional` needs.
 */
export function setsMonoSymbols(html: string): boolean {
	if (/<code\b[^>]*>(?:(?!<\/code>)[\s\S])*?[©®™±«»½¼¾²³‹]/.test(html)) {
		return true;
	}
	// Inline code draws › ↑ ↓ itself (see GLYPHS); a code block sets them in the font.
	return html.split(/(<pre\b[\s\S]*?<\/pre>)/).some((part) =>
		part.startsWith("<pre") && /[›↑↓]/.test(part.replace(/<[^>]*>/g, ""))
	);
}

/** Superscript digits; only ¹ ² ³ are in the fonts, so all become `<sup>`. */
const SUPERSCRIPTS = "⁰¹²³⁴⁵⁶⁷⁸⁹";
const SUPERSCRIPT = / ?[⁰¹²³⁴⁵⁶⁷⁸⁹]+/g;

/** Draws the symbols the fonts lack (see GLYPHS). */
function drawGlyphs(text: string): string {
	return text.replace(
		GLYPH,
		(glyph) =>
			`<span class="docs-glyph docs-glyph--${GLYPHS[glyph]}">${glyph}</span>`,
	);
}

/** The number a run of superscript digits stands for: "¹²" is 12. */
function superscriptNumber(digits: string): string {
	return [...digits.trim()].map((digit) => String(SUPERSCRIPTS.indexOf(digit)))
		.join("");
}

/**
 * Where footnotes are: a paragraph that opens with a superscript number is a
 * note, and so is each later number in it that opens a sentence (a few notes
 * can share one paragraph). Returns the note numbers on the page.
 */
function noteNumbers(html: string): Set<string> {
	const notes = new Set<string>();
	for (const [, body] of html.matchAll(/<p>([\s\S]*?)<\/p>/g)) {
		const text = body ?? "";
		if (!/^\s*[⁰¹²³⁴⁵⁶⁷⁸⁹]/.test(text)) continue;
		for (const [, digits] of text.matchAll(/(?:^\s*|\. )([⁰¹²³⁴⁵⁶⁷⁸⁹]+) /g)) {
			notes.add(superscriptNumber(digits ?? ""));
		}
	}
	return notes;
}

/**
 * A footnote number. In a note it is the note's anchor; elsewhere it links
 * to its note, and screen readers hear "note 4" rather than "p954".
 */
function footnote(
	number: string,
	isNote: boolean,
	notes: Set<string>,
	placed: Set<string>,
	referenced: Set<string>,
): string {
	if (isNote && !placed.has(number)) {
		placed.add(number);
		// The note's number leads back to where it was first cited.
		return referenced.has(number)
			? `<sup class="docs-note-num" id="note-${number}"><a class="docs-note-back" href="#ref-${number}"><span class="visually-hidden">Note </span>${number}<span aria-hidden="true">↑</span><span class="visually-hidden">, back to reference</span></a></sup>`
			: `<sup class="docs-note-num" id="note-${number}"><span class="visually-hidden">Note </span>${number}</sup>`;
	}
	if (!isNote && notes.has(number)) {
		const id = referenced.has(number) ? "" : ` id="ref-${number}"`;
		referenced.add(number);
		return `<sup${id}><a class="docs-note-ref" href="#note-${number}"><span class="visually-hidden"> note </span>${number}</a></sup>`;
	}
	return `<sup>${number}</sup>`;
}

/**
 * A footnote marker is an inline block, and a line may break before one, so
 * "p95" could end a line with its "7" alone on the next. The marker and the
 * word it hangs on are kept on one line.
 */
const MARKER_ON_WORD =
	/([^\s<>]+)(<sup(?: id="ref-\d+")?><a class="docs-note-ref"[^>]*>[\s\S]*?<\/a><\/sup>)/g;

/** The typesetting for one run of prose. */
function typesetText(
	text: string,
	inNote: boolean,
	notes: Set<string>,
	placed: Set<string>,
	referenced: Set<string>,
): string {
	return keepMarkersOnWords(
		typesetRun(text, inNote, notes, placed, referenced),
	);
}

function keepMarkersOnWords(html: string): string {
	return html.replace(MARKER_ON_WORD, '<span class="docs-nobr">$1$2</span>');
}

function typesetRun(
	text: string,
	inNote: boolean,
	notes: Set<string>,
	placed: Set<string>,
	referenced: Set<string>,
): string {
	return drawGlyphs(
		text
			// A comparison never ends a line apart from its number.
			.replace(/(&lt;|&gt;|&#x3[ce];|&#6[02];|[<>≤≥]) /gi, "$1\u00a0")
			// A footnote number hangs on its word: "blocks¹", not "blocks ¹".
			.replace(
				SUPERSCRIPT,
				(digits, offset: number, whole: string) => {
					const before = whole.slice(0, offset);
					const opensNote = inNote &&
						(/^\s*$/.test(before) || /\.\s*$/.test(before));
					return footnote(
						superscriptNumber(digits),
						opensNote,
						notes,
						placed,
						referenced,
					);
				},
			),
	);
}

/**
 * Footnote numbers, arrows, and comparisons in prose and tables, set in the
 * site's own faces. Inline code only has its missing symbols drawn (the
 * characters stay, so a copy is exact); code blocks are left as they are,
 * apart from the few symbols Geist Mono lacks, drawn one cell wide.
 */
export function typeset(html: string): string {
	const notes = noteNumbers(html);
	const placed = new Set<string>();
	const referenced = new Set<string>();
	let block = 0;
	let pre = 0;
	let code = 0;
	let paragraph = false;
	let inNote = false;
	return html.split(/(<[^>]*>)/).map((part) => {
		if (part.startsWith("<")) {
			if (/^<(?:pre|script|style)[\s>]/.test(part)) {
				block += 1;
				if (part.startsWith("<pre")) pre += 1;
			} else if (/^<\/(?:pre|script|style)>/.test(part)) {
				block -= 1;
				if (part === "</pre>") pre -= 1;
			} else if (/^<code[\s>]/.test(part)) code += 1;
			else if (part === "</code>") code -= 1;
			else if (part === "<p>") {
				paragraph = true;
				inNote = false;
			} else if (part === "</p>") paragraph = inNote = false;
			return part;
		}
		if (part === "") return part;
		if (block > 0) {
			return pre > 0 && block === pre ? drawCellGlyphs(part) : part;
		}
		if (code > 0) return drawGlyphs(part);
		// The first text of a paragraph decides whether it is a note.
		if (paragraph) {
			inNote = /^\s*[⁰¹²³⁴⁵⁶⁷⁸⁹]/.test(part);
			paragraph = false;
		}
		return typesetText(part, inNote, notes, placed, referenced);
	}).join("");
}

/** Each part of `html` outside code blocks, changed by `change`. */
function outsidePre(html: string, change: (part: string) => string): string {
	return html.split(/(<pre\b[\s\S]*?<\/pre>)/).map((part) =>
		part.startsWith("<pre") ? part : change(part)
	).join("");
}

/**
 * Parentheses around inline code sit closer to it: the code's own padding
 * and tint otherwise read as a space inside "(`canvist_crdt`)".
 */
export function tightenParens(html: string): string {
	return outsidePre(html, (part) =>
		part
			.replace(
				/\((?=(?:<a\b[^>]*>)?<code[\s>])/g,
				'<span class="docs-paren-open">(</span>',
			)
			.replace(
				/(<\/code>(?:<\/a>)?)\)/g,
				'$1<span class="docs-paren-close">)</span>',
			));
}

/** A paragraph's last word, when it is short enough to be left alone on a line. */
const LAST_TWO_WORDS = /(\S+) ([\p{L}\p{N}’'-]{1,8}[.,;:!?)\]”’"…]*)(\s*)$/u;

/**
 * A paragraph never ends on a short word alone: its last two words share a
 * line (`text-wrap: pretty` only stops a single short word, and not always).
 * Only plain text is joined, never words in code or a link, and only in
 * paragraphs long enough to wrap.
 */
export function keepLastWordsTogether(html: string): string {
	return outsidePre(
		html,
		(part) =>
			part.replace(/<p>([\s\S]*?)<\/p>/g, (paragraph, body: string) => {
				const text = body.replace(/<[^>]*>/g, " ");
				if (text.trim().split(/\s+/).length <= 8) return paragraph;
				const pieces = body.split(/(<[^>]*>)/);
				let depth = 0;
				let last = -1;
				let lastDepth = 0;
				pieces.forEach((piece, index) => {
					if (/^<(code|a)[\s>]/.test(piece)) depth += 1;
					else if (/^<\/(code|a)>/.test(piece)) depth -= 1;
					else if (!piece.startsWith("<") && piece.trim() !== "") {
						last = index;
						lastDepth = depth;
					}
				});
				if (last < 0 || lastDepth > 0) return paragraph;
				pieces[last] = (pieces[last] ?? "").replace(
					LAST_TWO_WORDS,
					"$1\u00a0$2$3",
				);
				return `<p>${pieces.join("")}</p>`;
			}),
	);
}

/**
 * Splits a page's HTML after its title and lede (the first paragraph right
 * after the h1), so the folded "On this page" list can sit between them and
 * the rest: a reader meets the page's title before its contents. Without a
 * lede the split falls right after the title; without a title, at the start.
 */
export function splitAfterLede(html: string): [string, string] {
	const title = html.indexOf("</h1>");
	if (title < 0) return ["", html];
	let end = title + "</h1>".length;
	const lede = /^\s*<p[\s>][\s\S]*?<\/p>/.exec(html.slice(end));
	if (lede !== null) end += lede[0].length;
	return [html.slice(0, end), html.slice(end)];
}

export function enhanceDocsHtml(html: string): string {
	return frameCode(
		wrapTables(
			keepShortCodeWhole(
				keepLastWordsTogether(tightenParens(
					typeset(
						weightTitle(
							keepProseWhole(keepCompoundsWhole(nameBrandTitle(html))),
						),
					),
				))
					.replace(
						HEADING,
						anchorHeading,
					),
			),
		),
	);
}
