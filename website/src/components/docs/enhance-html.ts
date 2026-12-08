/**
 * Build-time touches to the rendered markdown, so the article needs no
 * script for them: heading anchors, scrollable table regions, and a frame
 * around each code block for the copy button to sit in, and search weights.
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

function frameCode(html: string): string {
	return html.replace(
		/<pre class="astro-code[\s\S]*?<\/pre>/g,
		// Search ranks code low, so a word in a sample doesn't outrank the
		// page that explains it, and excerpts favour prose over markup.
		(pre) =>
			BOX_DRAWING.test(pre)
				? `<div class="docs-code docs-code--diagram" data-pagefind-weight="0.2">${pre}</div>`
				: `<div class="docs-code" data-pagefind-weight="0.2">${pre}</div>`,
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

export function enhanceDocsHtml(html: string): string {
	return frameCode(
		wrapTables(
			weightTitle(nameBrandTitle(html)).replace(HEADING, anchorHeading),
		),
	);
}
