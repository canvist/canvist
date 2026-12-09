/**
 * The page a mistyped address most likely meant, for the 404 page.
 *
 * Addresses are compared by their last segment, the part people mistype or
 * that a moved page keeps (`/docs/collaboration` for
 * `/docs/guides/collaboration`), and by the whole path. A guess must be close:
 * at most one edit in four characters, and exact for very short names, so
 * `/docs/nope` offers nothing rather than a random page. Where the folders
 * match exactly, a short name may carry one edit (`/services/synk` is Sync)
 * and a name typed without its vowels still counts (`/plygrnd` is the
 * playground).
 */

/** Levenshtein distance, stopping early once it passes `limit`. */
export function editDistance(a: string, b: string, limit = Infinity): number {
	if (Math.abs(a.length - b.length) > limit) return limit + 1;
	let previous = Array.from({ length: b.length + 1 }, (_, index) => index);
	for (let i = 1; i <= a.length; i++) {
		const current = [i];
		let best = i;
		for (let j = 1; j <= b.length; j++) {
			const cost = a[i - 1] === b[j - 1] ? 0 : 1;
			const value = Math.min(
				(previous[j] ?? 0) + 1,
				(current[j - 1] ?? 0) + 1,
				(previous[j - 1] ?? 0) + cost,
			);
			current.push(value);
			best = Math.min(best, value);
		}
		if (best > limit) return limit + 1;
		previous = current;
	}
	return previous[b.length] ?? 0;
}

function normalise(path: string): string {
	let decoded = path;
	try {
		decoded = decodeURIComponent(path);
	} catch {
		// A malformed escape stays as typed.
	}
	return decoded
		.toLowerCase()
		.replace(/\.html?$/, "")
		.replace(/\/(index|readme)$/, "")
		.replace(/\/+$/, "") || "/";
}

function lastSegment(path: string): string {
	return path.slice(path.lastIndexOf("/") + 1);
}

function parentOf(path: string): string {
	return path.slice(0, path.lastIndexOf("/"));
}

/**
 * How many edits a name of this length may carry and still be a guess. In
 * the same folder the choice is narrow, so a name of three or four
 * characters may carry one.
 */
export function allowance(name: string, sameFolder = false): number {
	if (name.length < 5) return sameFolder && name.length >= 3 ? 1 : 0;
	return Math.floor(name.length / 4);
}

/**
 * True when `typed` reads as `name` with letters left out (`plygrnd` for
 * `playground`): same first letter, the letters in order, and most of them.
 */
export function isShorthand(typed: string, name: string): boolean {
	if (typed.length < 4 || typed.length >= name.length) return false;
	if (typed[0] !== name[0] || typed.length < name.length * 0.6) return false;
	let at = 0;
	for (const letter of name) {
		if (letter === typed[at]) at++;
		if (at === typed.length) return true;
	}
	return false;
}

/**
 * Addresses people type for a page whose own address says something else.
 * `/docs/api` means the editor's API docs, not the Cloud REST API, though
 * `/docs/cloud/api` ends in the same name. A value with a `#` points at a
 * section and carries its own title, since the route list only names pages.
 */
const QUICK_START = "/docs/quick-start";
const UPGRADING: readonly [string, string] = [
	"/docs/quick-start#upgrading-from-021",
	"Upgrading from 0.2.1",
];
const CLOUD: readonly [string, string] = ["/services", "canvist Cloud"];
/** The org's SECURITY.md, as GitHub shows it for this repository. */
const SECURITY_POLICY = "https://github.com/canvist/canvist/security/policy";
const CLOUD_ACCESS: readonly [string, string] = [
	"/services",
	"canvist Cloud early access",
];
export const ALIASES: Readonly<
	Record<string, string | readonly [string, string]>
> = {
	// "API" alone most likely means the browser editor's API.
	"/docs/api": "/docs/reference/web-api",
	"/docs/apis": "/docs/reference",
	"/docs/api-reference": "/docs/reference",
	"/docs/reference/api": "/docs/reference/web-api",
	// Getting going: the platform picker.
	"/docs/getting-started": QUICK_START,
	"/docs/get-started": QUICK_START,
	"/docs/install": QUICK_START,
	"/docs/installation": QUICK_START,
	"/getting-started": QUICK_START,
	"/get-started": QUICK_START,
	"/install": QUICK_START,
	"/download": QUICK_START,
	"/downloads": QUICK_START,
	// Release notes live outside the docs.
	"/docs/changelog": "/changelog",
	"/changes": "/changelog",
	"/releases": "/changelog",
	"/release-notes": "/changelog",
	// Upgrading lands on the steps, not the page top.
	"/docs/upgrade": UPGRADING,
	"/docs/upgrading": UPGRADING,
	"/docs/migration": UPGRADING,
	"/docs/migrating": UPGRADING,
	"/upgrade": UPGRADING,
	"/migration": UPGRADING,
	// Self-hosting is a Cloud guide.
	"/docs/self-host": "/docs/cloud/self-hosting",
	"/docs/self-hosting": "/docs/cloud/self-hosting",
	"/self-host": "/docs/cloud/self-hosting",
	"/self-hosting": "/docs/cloud/self-hosting",
	// "colab" is too far from "collaboration" for edit distance.
	"/docs/guides/colab": "/docs/guides/collaboration",
	"/docs/colab": "/docs/guides/collaboration",
	"/docs/collab": "/docs/guides/collaboration",
	"/docs/collaboration": "/docs/guides/collaboration",
	"/docs/guides/collab": "/docs/guides/collaboration",
	"/collab": "/docs/guides/collaboration",
	"/colab": "/docs/guides/collaboration",
	"/collaboration": "/docs/guides/collaboration",
	// Pricing in the docs is the billing guide.
	"/docs/pricing": "/docs/cloud/billing",
	"/docs/billing": "/docs/cloud/billing",
	"/docs/cloud/pricing": "/docs/cloud/billing",
	"/docs/cloud/plans": "/docs/cloud/billing",
	"/docs/cloud/price": "/docs/cloud/billing",
	// What's live and what's next is on the services page.
	"/roadmap": "/services",
	// canvist Cloud is the services page; its docs are titled just "Overview".
	"/cloud": CLOUD,
	"/services/cloud": CLOUD,
	// There's no sign-in yet: Cloud projects are set up by hand in early access.
	"/login": CLOUD_ACCESS,
	"/signin": CLOUD_ACCESS,
	"/sign-in": CLOUD_ACCESS,
	"/signup": CLOUD_ACCESS,
	"/sign-up": CLOUD_ACCESS,
	"/dashboard": CLOUD_ACCESS,
	// Asking about a contract is the Enterprise plan.
	"/enterprise": ["/pricing", "the Enterprise plan"],
	// Off-site answers: the support inbox (SUPPORT.md) and the security policy (SECURITY.md).
	"/contact": ["mailto:support@canvist.dev", "support@canvist.dev"],
	"/support": ["mailto:support@canvist.dev", "support@canvist.dev"],
	"/security": [SECURITY_POLICY, "the security policy"],
	"/.well-known/security.txt": [SECURITY_POLICY, "the security policy"],
};

/** An alias that leaves the site: a mail address or a page on GitHub. */
export const isExternal = (target: string): boolean =>
	/^(mailto:|https?:)/.test(target);

/**
 * The nearest of `routes` (`[path, title]`) to `missed`, or `undefined` when
 * none is close. A docs address only matches docs pages. An alias wins when
 * its page is among the routes.
 */
export function nearestRoute<T extends readonly [string, string]>(
	missed: string,
	routes: readonly T[],
	extensions: readonly (readonly [string, string])[] = [],
): T | readonly [string, string] | undefined {
	const path = normalise(missed);
	if (path === "/") return undefined;
	const extension = extensionSection(path, extensions);
	if (extension) return extension;
	const alias = ALIASES[path];
	if (alias !== undefined) {
		const [target, title] = typeof alias === "string"
			? [alias, undefined]
			: alias;
		if (isExternal(target) && title !== undefined) return [target, title];
		const page = target.split("#")[0] ?? target;
		const aliased = routes.find((route) => route[0].toLowerCase() === page);
		if (aliased) {
			return title === undefined ? aliased : [target, title];
		}
	}
	const inDocs = path === "/docs" || path.startsWith("/docs/");
	const name = lastSegment(path);
	const folder = parentOf(path);
	let best: { route: T; score: number; whole: number } | undefined;
	for (const route of routes) {
		const candidate = route[0].toLowerCase();
		if (candidate === path) continue;
		if (inDocs && !candidate.startsWith("/docs")) continue;
		const sameFolder = parentOf(candidate) === folder;
		const limit = allowance(name, sameFolder);
		const target = lastSegment(candidate);
		let score = editDistance(name, target, limit);
		// Shorthand ranks after every real near miss.
		if (score > limit && sameFolder && isShorthand(name, target)) {
			score = limit + 0.5;
		} else if (score > limit) continue;
		const whole = editDistance(path, candidate);
		if (
			!best || score < best.score ||
			(score === best.score && whole < best.whole)
		) {
			best = { route, score, whole };
		}
	}
	return best?.route;
}

/**
 * `/docs/extensions/table` is how TipTap's docs address an extension; the
 * catalogue is one page with a section each. `extensions` lists those
 * sections as `[anchor, title]`. A name that matches a section (as written,
 * without an `extension-` prefix, or without a plural "s") goes to it; any
 * other name under `/docs/extensions/` goes to the catalogue's top.
 */
export function extensionSection(
	path: string,
	extensions: readonly (readonly [string, string])[],
): readonly [string, string] | undefined {
	const match = /^\/docs\/extensions\/([^/]+)$/.exec(path);
	if (!match?.[1]) return undefined;
	const name = match[1].replace(/^(?:extension|canvist)[-_]/, "").replace(
		/_/g,
		"-",
	);
	const wanted = [
		name,
		name.replace(/s$/, ""),
		name.replace(/-extension$/, ""),
	];
	const section = extensions.find(([anchor]) => wanted.includes(anchor));
	if (section) {
		return [`/docs/extensions#${section[0]}`, `the ${section[1]} extension`];
	}
	return extensions.length > 0
		? ["/docs/extensions", "the extension catalogue"]
		: undefined;
}
