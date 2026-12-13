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

interface Rule {
	selector: string;
	declarations: [string, string][];
}

const COLOR_VALUE =
	/^(?:#[0-9a-f]{3,8}|(?:rgba?|hsla?|oklch|oklab|lab|lch|hwb|color)\([^)]+\)|transparent|currentColor)$/i;

function parseRules(css: string): Rule[] | undefined {
	const rules: Rule[] = [];
	let i = 0;
	while (i < css.length) {
		while (i < css.length && /\s/.test(css[i]!)) i += 1;
		if (i >= css.length) break;
		if (css[i] === "@") return undefined;
		const open = css.indexOf("{", i);
		if (open < 0) return undefined;
		const selector = css.slice(i, open).trim();
		const close = css.indexOf("}", open + 1);
		if (close < 0) return undefined;
		const body = css.slice(open + 1, close);
		if (body.includes("{")) return undefined;
		const declarations: [string, string][] = [];
		for (const raw of splitDeclarations(body)) {
			const trimmed = raw.trim();
			if (!trimmed) continue;
			const colon = trimmed.indexOf(":");
			if (colon < 0) return undefined;
			declarations.push([
				trimmed.slice(0, colon).trim(),
				trimmed.slice(colon + 1).trim(),
			]);
		}
		rules.push({ selector, declarations });
		i = close + 1;
	}
	return rules;
}

function splitDeclarations(body: string): string[] {
	const out: string[] = [];
	let start = 0;
	let quote = "";
	let depth = 0;
	for (let i = 0; i < body.length; i += 1) {
		const ch = body[i]!;
		if (quote) {
			if (ch === "\\" && i + 1 < body.length) i += 1;
			else if (ch === quote) quote = "";
			continue;
		}
		if (ch === '"' || ch === "'") quote = ch;
		else if (ch === "(") depth += 1;
		else if (ch === ")" && depth > 0) depth -= 1;
		else if (ch === ";" && depth === 0) {
			out.push(body.slice(start, i));
			start = i + 1;
		}
	}
	out.push(body.slice(start));
	return out;
}

function mergeColorValue(light: string, dark: string): string | undefined {
	if (COLOR_VALUE.test(light) && COLOR_VALUE.test(dark)) {
		return `light-dark(${light},${dark})`;
	}
	// Handle shorthands like `1px solid #8a8580` where only one color token differs.
	const colorToken =
		/#[0-9a-f]{3,8}|(?:rgba?|hsla?|oklch|oklab|lab|lch|hwb|color)\([^)]+\)/gi;
	const lightTokens = [...light.matchAll(colorToken)];
	const darkTokens = [...dark.matchAll(colorToken)];
	if (
		lightTokens.length !== darkTokens.length ||
		lightTokens.length === 0
	) {
		return undefined;
	}
	let out = "";
	let lPos = 0;
	let dPos = 0;
	for (let i = 0; i < lightTokens.length; i += 1) {
		const lt = lightTokens[i]!;
		const dt = darkTokens[i]!;
		const lPrefix = light.slice(lPos, lt.index);
		const dPrefix = dark.slice(dPos, dt.index);
		if (lPrefix !== dPrefix) return undefined;
		out += lPrefix;
		out += lt[0] === dt[0] ? lt[0] : `light-dark(${lt[0]},${dt[0]})`;
		lPos = lt.index + lt[0].length;
		dPos = dt.index + dt[0].length;
	}
	if (light.slice(lPos) !== dark.slice(dPos)) return undefined;
	return out + light.slice(lPos);
}

function fallbackDarkCss(light: string, dark: string): string {
	return [
		light,
		`@media (prefers-color-scheme: dark){:root:not([data-theme="light"]){${dark}}}`,
		`:root[data-theme="dark"]{${dark}}`,
	].join("");
}

/**
 * Merges the light and dark stylesheets into a single stylesheet using CSS
 * `light-dark()` (governed by `:root`'s `color-scheme` in `tokens.css`), so
 * the full `.cv-doc` stylesheet is only emitted once. Falls back to scoped
 * dark overrides if any declaration differs in a non-color property.
 */
export function themedCss(light: string, dark: string): string {
	if (light === dark) return light;
	const lightRules = parseRules(light);
	const darkRules = parseRules(dark);
	if (
		!lightRules ||
		!darkRules ||
		lightRules.length !== darkRules.length
	) {
		return fallbackDarkCss(light, dark);
	}
	const merged: string[] = [];
	const darkOverrides: string[] = [];
	for (let i = 0; i < lightRules.length; i += 1) {
		const lr = lightRules[i]!;
		const dr = darkRules[i]!;
		if (
			lr.selector !== dr.selector ||
			lr.declarations.length !== dr.declarations.length
		) {
			return fallbackDarkCss(light, dark);
		}
		const decls: string[] = [];
		const overrides: string[] = [];
		for (let j = 0; j < lr.declarations.length; j += 1) {
			const [lProp, lVal] = lr.declarations[j]!;
			const [dProp, dVal] = dr.declarations[j]!;
			if (lProp !== dProp) return fallbackDarkCss(light, dark);
			if (lVal === dVal) {
				decls.push(`${lProp}:${lVal}`);
				continue;
			}
			const combined = mergeColorValue(lVal, dVal);
			if (combined !== undefined) {
				decls.push(`${lProp}:${combined}`);
			} else {
				decls.push(`${lProp}:${lVal}`);
				overrides.push(`${dProp}:${dVal}`);
			}
		}
		merged.push(`${lr.selector}{${decls.join(";")}}`);
		if (overrides.length > 0) {
			darkOverrides.push(`${dr.selector}{${overrides.join(";")}}`);
		}
	}
	const base = merged.join("");
	return darkOverrides.length > 0
		? fallbackDarkCss(base, darkOverrides.join(""))
		: base;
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
