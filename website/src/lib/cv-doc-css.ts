/**
 * Fitting the stylesheet canvist's server renderer (`@canvist/ssr`)
 * writes to the site: a fluid width, both colour schemes, and the page
 * colour the canvas paints behind the document.
 */

/**
 * `css` with `.cv-doc` sized by the element it sits in instead of fixed at
 * the width it was rendered at. The editor wraps to that element's width,
 * and the HTML wraps the same lines at any width (`pixel-render.ts` checks that).
 */
export function fluid(css: string, width: number): string {
	const fixed = `width:${width}px;`;
	if (css.split(fixed).length !== 2) {
		throw new Error(`Expected one "${fixed}" in canvist's stylesheet`);
	}
	return css.replace(fixed, "width:auto;");
}

/** The `.cv-doc` background in canvist's stylesheet. */
export function pageColor(css: string): string {
	const color = /\.cv-doc\{[^}]*background-color:(#[0-9a-f]{6})/i.exec(css)
		?.[1];
	if (color === undefined) {
		throw new Error("canvist's stylesheet sets no .cv-doc background");
	}
	return color;
}

/**
 * The light stylesheet, overridden by the dark one wherever the site is
 * dark: when `data-theme` pins it, or when the system is dark and nothing
 * pins light (as `src/styles/tokens.css` decides). Nesting scopes the dark
 * rules under `:root`, which also makes them win over the light ones.
 */
export function themedCss(light: string, dark: string): string {
	return [
		light,
		`@media (prefers-color-scheme: dark){:root:not([data-theme="light"]){${dark}}}`,
		`:root[data-theme="dark"]{${dark}}`,
	].join("");
}

/**
 * `css` with list markers hidden from assistive tech. The markers are
 * `::before` content, which screen readers read out ("bullet •") on top of
 * the list semantics the `<ul>` and `<ol>` already carry. Browsers without
 * the `content: "x" / ""` alt-text syntax keep the plain declaration before
 * it.
 */
export function silentMarkers(css: string): string {
	return css.replace(
		/(\.cv-mk-[a-z0-9]+::before\{content:)([^;}]+)/g,
		'$1$2;content:$2 / ""',
	);
}

/**
 * The server-rendered `.cv-doc` named as a document, as the live editor
 * that replaces it is, so its heading sits inside a named region instead of
 * in the page's outline.
 */
export function namedDocument(html: string, label: string): string {
	const open = '<div class="cv-doc">';
	if (!html.startsWith(open)) {
		throw new Error(`Expected canvist's HTML to start with ${open}`);
	}
	return `<div class="cv-doc" role="document" aria-label="${label}">${
		html.slice(open.length)
	}`;
}

/**
 * Aligns `@canvist/ssr`'s bold weight (`700`) with the site's `--w-strong`
 * token (`650`), so no element on the landing page uses an off-scale weight.
 */
export function tokenWeights(css: string): string {
	return css.replace(/font-weight:\s*700\b/g, "font-weight:var(--w-strong)");
}
