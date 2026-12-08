/**
 * Build-time touches to the rendered markdown, so the article needs no
 * script for them: heading anchors, scrollable table regions, and a frame
 * around each code block for the copy button to sit in, search weights, and
 * short inline code that never breaks.
 *
 * The input is the HTML the markdown pipeline emits, whose shapes are fixed:
 * headings carry one `id`, and tables and `<pre>` blocks never nest.
 */

const HEADING = /<h([2-4]) id="([^"]+)">([\s\S]*?)<\/h\1>/g;

/**
 * The anchor has no text node (CSS draws the `#`), so search indexes and
 * section titles read the heading alone.
 */
function anchorHeading(
	_match: string,
	level: string,
	id: string,
	inner: string,
): string {
	const name = inner.replace(/<[^>]*>/g, "").replace(/"/g, "&quot;").trim();
	const anchor =
		`<a class="docs-anchor" href="#${id}" aria-label="Link to: ${name}"></a>`;
	return `<h${level} id="${id}">${inner}${anchor}</h${level}>`;
}

/**
 * A cell reads as a measurement when it starts with a number, after an
 * optional comparison: "0.29 µs", "< 100 µs", "≥ 99% / ≥ 85%", "1,000 of
 * 1,000". Markup and footnote markers don't count.
 */
const MEASUREMENT = /^[<>≤≥~≈±+−-]?\s*\d/;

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
			text !== "" && text !== "—" && text !== "–" && text !== "-"
		);
		const numbers = cells.filter((text) => MEASUREMENT.test(text)).length;
		if (cells.length > 0 && numbers / cells.length >= 0.8) numeric.add(column);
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
			return `<div class="docs-table" role="region" aria-label="${label}" tabindex="0">${
				alignNumbers(table)
			}</div>`;
		},
	);
}

/** Box-drawing characters: a block that draws a diagram needs tight lines. */
export const BOX_DRAWING = /[\u2500-\u257F]/;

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
 * Each block gets a header row: its language on the left, and (once the
 * page's script runs) Copy and Run on the right, so no button ever sits on
 * a line of code. The row is in the HTML from the start, so adding the
 * buttons never moves anything.
 */
function frameCode(html: string): string {
	return html.replace(
		/<pre class="astro-code[\s\S]*?<\/pre>/g,
		(pre) => {
			const diagram = BOX_DRAWING.test(pre);
			const language = /data-language="([^"]*)"/.exec(pre)?.[1] ?? "";
			const name = diagram ? "Diagram" : (LANGUAGES[language] ?? "");
			const head =
				`<div class="docs-code__head" data-pagefind-ignore><span class="docs-code__lang">${name}</span></div>`;
			// Search ranks code low, so a word in a sample doesn't outrank the
			// page that explains it, and excerpts favour prose over markup.
			return `<div class="${
				diagram ? "docs-code docs-code--diagram" : "docs-code"
			}" data-pagefind-weight="0.2">${head}${pre}</div>`;
		},
	);
}

/** A page's own title outranks any heading or word inside another page. */
function weightTitle(html: string): string {
	return html.replace(/<h1(?=[\s>])/, '<h1 data-pagefind-weight="10"');
}

/**
 * The book's readme opens with the lockup as its only heading. Both theme
 * variants say "canvist", so the page's h1 would read as the name alone; the
 * images become decoration and the heading says what the page is.
 */
function nameBrandTitle(html: string): string {
	return html.replace(
		/<h1 class="brand-title">([\s\S]*?)<\/h1>/,
		(_match, inner: string) =>
			`<h1 class="brand-title">${
				inner.replace(/alt="canvist"/g, 'alt=""')
			}<span class="visually-hidden">canvist documentation</span></h1>`,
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
			: part.replace(/<code>([\s\S]*?)<\/code>/g, (match, inner: string) =>
				visibleLength(inner) <= SHORT_CODE
					? `<code class="docs-nw">${inner}</code>`
					: match)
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
	"−": "minus",
	"▸": "tri",
	"›": "rsaquo",
};
const GLYPH = new RegExp(`[${Object.keys(GLYPHS).join("")}]`, "g");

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

/** The typesetting for one run of prose. */
function typesetText(text: string): string {
	return drawGlyphs(
		text
			// A comparison never ends a line apart from its number.
			.replace(/(&lt;|&gt;|&#x3[ce];|&#6[02];|[<>≤≥]) /gi, "$1\u00a0")
			// A footnote number hangs on its word: "blocks¹", not "blocks ¹".
			.replace(
				SUPERSCRIPT,
				(digits) =>
					`<sup>${
						[...digits.trim()].map((digit) =>
							String(SUPERSCRIPTS.indexOf(digit))
						).join("")
					}</sup>`,
			),
	);
}

/**
 * Footnote numbers, arrows, and comparisons in prose and tables, set in the
 * site's own faces. Inline code only has its missing symbols drawn (the
 * characters stay, so a copy is exact); code blocks are left exactly as
 * they are.
 */
export function typeset(html: string): string {
	let block = 0;
	let code = 0;
	return html.split(/(<[^>]*>)/).map((part) => {
		if (part.startsWith("<")) {
			if (/^<(?:pre|script|style)[\s>]/.test(part)) block += 1;
			else if (/^<\/(?:pre|script|style)>/.test(part)) block -= 1;
			else if (/^<code[\s>]/.test(part)) code += 1;
			else if (part === "</code>") code -= 1;
			return part;
		}
		if (block > 0 || part === "") return part;
		return code > 0 ? drawGlyphs(part) : typesetText(part);
	}).join("");
}

export function enhanceDocsHtml(html: string): string {
	return frameCode(
		wrapTables(
			keepShortCodeWhole(
				typeset(weightTitle(nameBrandTitle(html))).replace(
					HEADING,
					anchorHeading,
				),
			),
		),
	);
}
