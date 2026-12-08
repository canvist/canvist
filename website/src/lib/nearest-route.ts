/**
 * The page a mistyped address most likely meant, for the 404 page.
 *
 * Addresses are compared by their last segment, the part people mistype or
 * that a moved page keeps (`/docs/collaboration` for
 * `/docs/guides/collaboration`), and by the whole path. A guess must be close:
 * at most one edit in four characters, and exact for very short names, so
 * `/docs/nope` offers nothing rather than a random page.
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

/** How many edits a name of this length may carry and still be a guess. */
function allowance(name: string): number {
	return name.length < 5 ? 0 : Math.floor(name.length / 4);
}

/**
 * The nearest of `routes` (`[path, title]`) to `missed`, or `undefined` when
 * none is close. A docs address only matches docs pages.
 */
export function nearestRoute<T extends readonly [string, string]>(
	missed: string,
	routes: readonly T[],
): T | undefined {
	const path = normalise(missed);
	if (path === "/") return undefined;
	const inDocs = path === "/docs" || path.startsWith("/docs/");
	const name = lastSegment(path);
	const limit = allowance(name);
	let best: { route: T; score: number; whole: number } | undefined;
	for (const route of routes) {
		const candidate = route[0].toLowerCase();
		if (candidate === path) continue;
		if (inDocs && !candidate.startsWith("/docs")) continue;
		const score = editDistance(name, lastSegment(candidate), limit);
		if (score > limit) continue;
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
