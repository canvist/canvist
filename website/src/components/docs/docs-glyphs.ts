/**
 * Per-page CSS for `.docs-glyph` symbols emitted by `enhance-html.ts`.
 *
 * Keeping the SVG masks out of the shared `docs.css` stylesheet avoids shipping
 * ~4.5 KB of unused data-URI masks on every docs page; each page inlines only
 * the rules for the glyph classes that actually appear in its HTML.
 */

interface GlyphRule {
	readonly mask: string;
	readonly width?: string;
}

const GLYPH_RULES: Readonly<Record<string, GlyphRule>> = {
	rarr: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16' fill='none' stroke='%23000' stroke-width='1.4' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M2.5 8.3h10.5M9.4 4.7l3.6 3.6-3.6 3.6'/%3E%3C/svg%3E\")",
	},
	larr: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16' fill='none' stroke='%23000' stroke-width='1.4' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M13.5 8.3H3M6.6 4.7 3 8.3l3.6 3.6'/%3E%3C/svg%3E\")",
	},
	harr: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16' fill='none' stroke='%23000' stroke-width='1.4' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M2.5 8.3h11M5.6 5.2 2.5 8.3l3.1 3.1M10.4 5.2l3.1 3.1-3.1 3.1'/%3E%3C/svg%3E\")",
	},
	uarr: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 16' fill='none' stroke='%23000' stroke-width='1.4' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M5 12.6V2.4M1.6 5.8 5 2.4l3.4 3.4'/%3E%3C/svg%3E\")",
		width: "0.625em",
	},
	darr: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 16' fill='none' stroke='%23000' stroke-width='1.4' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M5 2.4v10.2M1.6 9.2 5 12.6l3.4-3.4'/%3E%3C/svg%3E\")",
		width: "0.625em",
	},
	le: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 11 16' fill='none' stroke='%23000' stroke-width='1.4' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M9 3.6 2 7l7 3.4M2 12.6h7'/%3E%3C/svg%3E\")",
		width: "0.6875em",
	},
	ge: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 11 16' fill='none' stroke='%23000' stroke-width='1.4' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M2 3.6 9 7l-7 3.4M2 12.6h7'/%3E%3C/svg%3E\")",
		width: "0.6875em",
	},
	ne: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 11 16' fill='none' stroke='%23000' stroke-width='1.4' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M2 6.6h7M2 10h7M7.4 3.6 3.6 13'/%3E%3C/svg%3E\")",
		width: "0.6875em",
	},
	sm: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 13 16' fill='none' stroke='%23000' stroke-width='1.1' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M4.6 3.6c-.4-.5-1-.7-1.6-.7-.9 0-1.5.5-1.5 1.2 0 1.6 3.3.9 3.3 2.6 0 .8-.7 1.3-1.7 1.3-.7 0-1.3-.3-1.7-.8M7 8.2V3l2.4 3.4L11.8 3v5.2'/%3E%3C/svg%3E\")",
		width: "0.8125em",
	},
	minus: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 11 16' fill='none' stroke='%23000' stroke-width='1.4' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M2 8.3h7'/%3E%3C/svg%3E\")",
		width: "0.6875em",
	},
	tri: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 16' fill='%23000'%3E%3Cpath d='M3 4.8l5 3.5-5 3.5z'/%3E%3C/svg%3E\")",
		width: "0.625em",
	},
	rsaquo: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 16' fill='none' stroke='%23000' stroke-width='1.4' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M3 5.2l3 3.1-3 3.1'/%3E%3C/svg%3E\")",
		width: "0.5em",
	},
	cmd: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 16' fill='none' stroke='%23000' stroke-width='1.1' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M3.4 6.2h3.2v3.2H3.4zM3.4 6.2H1.9a1.5 1.5 0 1 1 1.5-1.5zM6.6 6.2V4.7a1.5 1.5 0 1 1 1.5 1.5zM6.6 9.4h1.5a1.5 1.5 0 1 1-1.5 1.5zM3.4 9.4v1.5a1.5 1.5 0 1 1-1.5-1.5z'/%3E%3C/svg%3E\")",
	},
	shift: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 16' fill='none' stroke='%23000' stroke-width='1.1' stroke-linejoin='round'%3E%3Cpath d='M5 2.8l4.4 4.8H7v4.8H3V7.6H.6z'/%3E%3C/svg%3E\")",
	},
	opt: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 16' fill='none' stroke='%23000' stroke-width='1.2' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M.6 3.6h2.8l3.2 8.8h2.8M6 3.6h3.4'/%3E%3C/svg%3E\")",
	},
	ctrl: {
		mask:
			"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 16' fill='none' stroke='%23000' stroke-width='1.2' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M1.4 7.4 5 3.4l3.6 4'/%3E%3C/svg%3E\")",
	},
};

const RARR_CELL_MASK =
	"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 16' fill='none' stroke='%23000' stroke-width='1.2' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M.8 8.3h8.4M5.8 4.9l3.4 3.4-3.4 3.4'/%3E%3C/svg%3E\")";

const BASE_GLYPH_CSS =
	".docs-glyph{display:inline-block;width:var(--glyph-width,1em);height:1em;line-height:1;overflow:hidden;vertical-align:-0.2em;white-space:nowrap;-webkit-text-fill-color:transparent;background:currentColor;-webkit-mask:var(--glyph) center/100% 100% no-repeat;mask:var(--glyph) center/100% 100% no-repeat}" +
	"@media(forced-colors:active){.docs-glyph{forced-color-adjust:none;background:CanvasText}a .docs-glyph{background:LinkText}}";

const CELL_GLYPH_CSS =
	".docs-glyph--cell{--glyph-width:0.6em;-webkit-mask-size:contain;mask-size:contain}";

/**
 * Returns minimal CSS defining only the `.docs-glyph--*` masks actually used
 * in `html`, or `""` when the page has no drawn glyphs.
 */
export function glyphCssFor(html: string): string {
	if (!html.includes("docs-glyph")) return "";
	const used = new Set<string>();
	for (const match of html.matchAll(/docs-glyph--([a-z]+)/g)) {
		const name = match[1];
		if (name !== undefined && name !== "cell") used.add(name);
	}
	if (used.size === 0) return "";
	const rules: string[] = [BASE_GLYPH_CSS];
	const hasCell = html.includes("docs-glyph--cell");
	if (hasCell) rules.push(CELL_GLYPH_CSS);
	for (const name of used) {
		const def = GLYPH_RULES[name];
		if (!def) continue;
		const width = def.width ? `;--glyph-width:${def.width}` : "";
		rules.push(`.docs-glyph--${name}{--glyph:${def.mask}${width}}`);
	}
	if (hasCell && html.includes("docs-glyph--cell docs-glyph--rarr")) {
		rules.push(`.docs-glyph--cell.docs-glyph--rarr{--glyph:${RARR_CELL_MASK}}`);
	}
	return rules.join("");
}
