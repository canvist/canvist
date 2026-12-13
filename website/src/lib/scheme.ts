/**
 * Shared colour-scheme helpers: pinned by `data-theme` on `<html>`, or the
 * system's `prefers-color-scheme`.
 */
export type ColorScheme = "light" | "dark";

let darkQuery: MediaQueryList | undefined;
function query(): MediaQueryList | undefined {
	if (darkQuery === undefined && typeof matchMedia === "function") {
		darkQuery = matchMedia("(prefers-color-scheme: dark)");
	}
	return darkQuery;
}

/** The site's colour scheme: pinned by `data-theme`, or the system's. */
export function colorScheme(): ColorScheme {
	const pinned = document.documentElement.dataset["theme"];
	if (pinned === "light" || pinned === "dark") return pinned;
	return query()?.matches ? "dark" : "light";
}

/**
 * Calls `callback` whenever the colour scheme may have changed: the theme
 * toggle pinned one, or the system switched. Returns an unsubscribe handle.
 */
export function onColorSchemeChange(callback: () => void): () => void {
	const media = query();
	document.addEventListener("canvist:theme", callback);
	media?.addEventListener("change", callback);
	return () => {
		document.removeEventListener("canvist:theme", callback);
		media?.removeEventListener("change", callback);
	};
}
