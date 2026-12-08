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
 * `/docs/cloud/api` ends in the same name.
 */
export const ALIASES: Readonly<Record<string, string>> = {
	"/docs/api": "/docs/reference",
	"/docs/apis": "/docs/reference",
	"/docs/api-reference": "/docs/reference",
	"/docs/reference/api": "/docs/reference",
};

/**
 * The nearest of `routes` (`[path, title]`) to `missed`, or `undefined` when
 * none is close. A docs address only matches docs pages. An alias wins when
 * its page is among the routes.
 */
export function nearestRoute<T extends readonly [string, string]>(
	missed: string,
	routes: readonly T[],
): T | undefined {
	const path = normalise(missed);
	if (path === "/") return undefined;
	const alias = ALIASES[path];
	const aliased = alias === undefined
		? undefined
		: routes.find((route) => route[0].toLowerCase() === alias);
	if (aliased) return aliased;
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
