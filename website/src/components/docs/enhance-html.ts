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
			return `<div class="docs-table" role="region" aria-label="${label}" tabindex="0">${table}</div>`;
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

export function enhanceDocsHtml(html: string): string {
	return frameCode(
		wrapTables(
			keepShortCodeWhole(
				weightTitle(nameBrandTitle(html)).replace(HEADING, anchorHeading),
			),
		),
	);
}
