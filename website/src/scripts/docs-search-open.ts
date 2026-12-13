/**
 * Opens and closes the docs search dialog, and loads the search itself
 * (`docs-search.ts`, with its best bets) only when a reader shows intent: a
 * pointer over or focus on a search button, a click, the shortcut, or a link
 * that arrives asking for search. The dialog opens at once, in the reader's
 * own gesture, so the field takes focus (and the touch keyboard comes up)
 * before the search module has finished loading.
 */

import { searchOnArrival } from "../components/docs/search-arrival.ts";
import docsSearchCssUrl from "../styles/docs-search.css?url";
import type { DocsSearch } from "./docs-search.ts";

let searchCssLoaded = false;
function ensureSearchCss(): void {
	if (searchCssLoaded) return;
	searchCssLoaded = true;
	if (!document.querySelector(`link[href="${docsSearchCssUrl}"]`)) {
		const link = document.createElement("link");
		link.rel = "stylesheet";
		link.href = docsSearchCssUrl;
		document.head.append(link);
	}
}

function isEditable(target: EventTarget | null): boolean {
	return target instanceof HTMLElement &&
		(target.isContentEditable || target instanceof HTMLInputElement ||
			target instanceof HTMLTextAreaElement ||
			target instanceof HTMLSelectElement);
}

export function mountDocsSearchOpener(): void {
	const found = document.querySelector("#docs-search");
	if (!(found instanceof HTMLDialogElement)) return;
	const dialog: HTMLDialogElement = found;
	const input = dialog.querySelector("input");
	const triggers = document.querySelectorAll<HTMLButtonElement>(
		"[data-docs-search-open]",
	);

	let loading: Promise<DocsSearch> | undefined;
	function load(): Promise<DocsSearch> {
		ensureSearchCss();
		loading ??= import("./docs-search.ts").then((module) =>
			module.mountDocsSearch(dialog)
		);
		// A failed load (a dropped connection) is retried on the next intent.
		loading.catch(() => {
			loading = undefined;
		});
		return loading;
	}

	if (/Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent)) {
		for (const kbd of document.querySelectorAll("[data-docs-kbd]")) {
			// "Cmd", not "⌘": the mono subset has no ⌘, and a fallback glyph sits low.
			kbd.textContent = "Cmd K";
		}
	}

	function open(): Promise<DocsSearch> {
		ensureSearchCss();
		if (!dialog.open) dialog.showModal();
		input?.select();
		for (const trigger of triggers) {
			trigger.setAttribute("aria-expanded", "true");
		}
		const search = load();
		search.then((api) => api.opened()).catch(() => undefined);
		return search;
	}

	for (const trigger of triggers) {
		trigger.addEventListener("click", () => void open());
		// Load on intent, module and index both, so the first search doesn't
		// wait for either.
		const warm = () => {
			load().then((api) => api.warm()).catch(() => undefined);
		};
		trigger.addEventListener("pointerenter", warm, { once: true });
		trigger.addEventListener("focus", warm, { once: true });
	}

	// `/docs#search` or `/docs?search` (the 404 page links there) opens search
	// on arrival; `#search=<query>` or `?search=<query>` also runs that query.
	const arrival = searchOnArrival(location.hash, location.search);
	if (arrival !== undefined) {
		history.replaceState(null, "", location.pathname);
		const search = open();
		if (arrival !== "") {
			search.then((api) => api.run(arrival)).catch(() => undefined);
		}
	}

	// One Escape closes: a search field's own Escape would only clear it first.
	input?.addEventListener("keydown", (event) => {
		if (event.key !== "Escape") return;
		event.preventDefault();
		dialog.close();
	});

	dialog.querySelector("[data-docs-search-close]")?.addEventListener(
		"click",
		() => dialog.close(),
	);
	dialog.addEventListener("close", () => {
		for (const trigger of triggers) {
			trigger.setAttribute("aria-expanded", "false");
		}
		// Opened on arrival (from `/docs#search`), the dialog had no opener to
		// hand focus back to; give it to the search button the reader can see.
		if (
			document.activeElement === document.body ||
			document.activeElement === null
		) {
			[...triggers].find((trigger) => trigger.checkVisibility())?.focus();
		}
	});
	// A click on the dialog itself (not its panel) is a click on the backdrop.
	dialog.addEventListener("click", (event) => {
		if (event.target === dialog) dialog.close();
	});

	addEventListener("hashchange", () => {
		if (dialog.open) dialog.close();
	});

	document.addEventListener("keydown", (event) => {
		const shortcut = event.key.toLowerCase() === "k" &&
			(event.metaKey || event.ctrlKey);
		const slash = event.key === "/" && !isEditable(event.target);
		if (!shortcut && !slash) return;
		event.preventDefault();
		if (dialog.open && shortcut) dialog.close();
		else void open();
	});
}
