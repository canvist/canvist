/**
 * The docs search results: querying, ranking and listing. `docs-search-open.ts`
 * opens and closes the dialog and imports this module on first intent, so
 * pages that never search don't load it. Pagefind's index only exists after
 * `deno task build` (it runs over `dist`), so it is imported on first open and
 * the dev server explains why there are no results instead of failing
 * silently.
 */

import {
	cleanExcerpt,
	FALLBACK_HIT,
	MAX_HITS,
	noMatchStatus,
	PENDING_STATUS,
	readRelevant,
	type SearchHit,
	statusFor,
	withBestBet,
} from "../components/docs/search-results.ts";

/** The slice of Pagefind's JS API (v1) this modal uses. */
interface PagefindSubResult {
	title: string;
	url: string;
	/** HTML: page text with the matched words wrapped in `<mark>`. */
	excerpt: string;
	locations: number[];
}

interface PagefindResultData {
	url: string;
	excerpt: string;
	meta: { title?: string };
	sub_results: PagefindSubResult[];
}

interface PagefindResult {
	id: string;
	data(): Promise<PagefindResultData>;
}

interface PagefindResponse {
	results: PagefindResult[];
}

interface Pagefind {
	options(options: {
		excerptLength?: number;
		ranking?: { pageLength?: number };
	}): Promise<void>;
	init(): Promise<void>;
	/** Resolves `null` when a newer call superseded this one. */
	debouncedSearch(
		term: string,
		options?: Record<string, never>,
		debounceMs?: number,
	): Promise<PagefindResponse | null>;
}

const PAGEFIND_PATH = "/pagefind/pagefind.js";

function isPagefind(value: unknown): value is Pagefind {
	return typeof value === "object" && value !== null &&
		"debouncedSearch" in value && typeof value.debouncedSearch === "function" &&
		"options" in value && typeof value.options === "function" &&
		"init" in value && typeof value.init === "function";
}

let pagefind: Promise<Pagefind> | undefined;

async function importPagefind(): Promise<Pagefind> {
	// A variable path keeps Vite from bundling a file that only exists in `dist`.
	const module: unknown = await import(/* @vite-ignore */ PAGEFIND_PATH);
	if (!isPagefind(module)) {
		throw new Error(`${PAGEFIND_PATH} is not the Pagefind API`);
	}
	// A long concept page shouldn't lose to a short one for mentioning a term
	// less densely, so page length counts for less than Pagefind's 0.75.
	await module.options({ excerptLength: 22, ranking: { pageLength: 0.3 } });
	await module.init();
	return module;
}

function loadPagefind(): Promise<Pagefind> {
	if (pagefind !== undefined) return pagefind;
	const loading = importPagefind();
	pagefind = loading;
	// A failed load is retried on the next search, not cached for the page's life.
	loading.catch(() => {
		if (pagefind === loading) pagefind = undefined;
	});
	return loading;
}

/** Built pages are `.html` files; the site links to them without the extension. */
function siteUrl(url: string): string {
	return url.replace(/\.html(?=$|[#?])/, "");
}

function toHit(data: PagefindResultData): SearchHit {
	const title = data.meta.title ?? siteUrl(data.url);
	// The section with the most matches is the best place to land.
	const best = data.sub_results.reduce<PagefindSubResult | undefined>(
		(
			top,
			sub,
		) => (top === undefined || sub.locations.length > top.locations.length
			? sub
			: top),
		undefined,
	);
	const section = best !== undefined && best.title !== title
		? best.title
		: undefined;
	return {
		title,
		section,
		url: siteUrl(best?.url ?? data.url),
		excerpt: cleanExcerpt(best?.excerpt ?? data.excerpt),
	};
}

function required<T extends Element>(
	root: ParentNode,
	selector: string,
	type: new () => T,
): T {
	const element = root.querySelector(selector);
	if (!(element instanceof type)) {
		throw new Error(`Docs search is missing ${selector}`);
	}
	return element;
}

/** What the opener calls once this module has loaded. */
export interface DocsSearch {
	/** The dialog just opened: start fetching the index. */
	opened(): void;
	/** A reader showed intent to search: fetch the index ahead of the first search. */
	warm(): void;
	/** Run `term`, as typed into the field. */
	run(term: string): void;
}

export function mountDocsSearch(dialog: HTMLDialogElement): DocsSearch {
	const input = required(dialog, "input", HTMLInputElement);
	const list = required(dialog, "[role=listbox]", HTMLElement);
	const status = required(dialog, "[data-docs-search-status]", HTMLElement);
	const more = required(dialog, "[data-docs-search-more]", HTMLButtonElement);
	const clear = dialog.querySelector<HTMLButtonElement>(
		"[data-docs-search-clear]",
	);
	const idleMessage = status.textContent?.trim() ?? "";

	let hits: HTMLAnchorElement[] = [];
	let active = -1;
	let latest = "";
	// The search whose every match is listed, after "Show all".
	let expanded = "";
	// Shows "Searching…" when a search takes long enough to notice (a cold
	// index on a slow connection), never on every keystroke.
	let pending: ReturnType<typeof setTimeout> | undefined;

	function syncClear(): void {
		if (clear !== null) clear.hidden = input.value === "";
	}

	function setActive(index: number, scroll = false): void {
		hits[active]?.setAttribute("aria-selected", "false");
		active = hits.length === 0 ? -1 : (index + hits.length) % hits.length;
		const hit = hits[active];
		if (hit === undefined) {
			input.removeAttribute("aria-activedescendant");
			return;
		}
		hit.setAttribute("aria-selected", "true");
		input.setAttribute("aria-activedescendant", hit.id);
		if (scroll) hit.scrollIntoView({ block: "nearest" });
	}

	function show(
		message: string,
		results: readonly SearchHit[] = [],
		hidden = 0,
		complete = true,
	): void {
		clearTimeout(pending);
		status.textContent = message;
		more.hidden = hidden === 0;
		more.disabled = false;
		more.removeAttribute("aria-busy");
		// A number only when every result was read and it is the real total.
		more.textContent = complete
			? `Show all ${results.length + hidden}`
			: "Show all matches";
		list.replaceChildren(...results.map(renderHit));
		hits = [...list.querySelectorAll<HTMLAnchorElement>("[role=option]")];
		input.setAttribute("aria-expanded", String(hits.length > 0));
		active = -1;
		setActive(0);
	}

	let renderedTerm = "";

	function renderHit(hit: SearchHit, index: number): HTMLAnchorElement {
		const link = document.createElement("a");
		link.className = "docs-search__hit";
		link.id = `docs-search-hit-${index}`;
		link.href = hit.url;
		link.setAttribute("role", "option");
		link.setAttribute("aria-selected", "false");
		link.tabIndex = -1;
		const heading = document.createElement("span");
		heading.className = "docs-search__hit-title";
		// The option's name is its title and section; the excerpt describes it.
		heading.id = `${link.id}-title`;
		link.setAttribute("aria-labelledby", heading.id);
		heading.textContent = hit.title;
		if (hit.section !== undefined) {
			const sep = document.createElement("span");
			sep.className = "visually-hidden";
			sep.textContent = ", ";
			const section = document.createElement("span");
			section.className = "docs-search__hit-section";
			section.textContent = hit.section;
			heading.append(sep, section);
		}
		const excerpt = document.createElement("span");
		excerpt.className = "docs-search__hit-excerpt";
		excerpt.id = `${link.id}-excerpt`;
		link.setAttribute("aria-describedby", excerpt.id);
		// Pagefind escapes the page text and adds only `<mark>` around matches.
		excerpt.innerHTML = hit.excerpt;
		link.append(heading, excerpt);
		link.addEventListener("pointermove", (event) => {
			if (event.pointerType === "mouse" && active !== index) {
				setActive(index, false);
			}
		});
		return link;
	}

	// Same-page `#anchor` results don't reload the document, so close the modal
	// before navigation runs and move focus to the target heading instead of
	// letting dialog focus restoration pull back to the top bar.
	list.addEventListener("click", (event) => {
		if (!(event.target instanceof Element)) return;
		const link = event.target.closest<HTMLAnchorElement>("a[role=option]");
		if (link === null) return;
		if (
			event.metaKey || event.ctrlKey || event.shiftKey || event.altKey ||
			event.button !== 0
		) {
			return;
		}
		const targetUrl = new URL(link.href, location.href);
		const samePageHash = targetUrl.origin === location.origin &&
			targetUrl.pathname === location.pathname &&
			targetUrl.hash.length > 1;
		if (dialog.open) dialog.close();
		if (samePageHash) {
			const id = decodeURIComponent(targetUrl.hash.slice(1));
			requestAnimationFrame(() => {
				const target = document.getElementById(id);
				if (!target) return;
				if (!target.hasAttribute("tabindex")) {
					target.setAttribute("tabindex", "-1");
				}
				target.focus();
			});
		}
	});

	async function search(term: string): Promise<void> {
		latest = term;
		if (term === "") {
			renderedTerm = "";
			show(idleMessage);
			return;
		}
		clearTimeout(pending);
		pending = setTimeout(() => {
			if (term === latest) status.textContent = PENDING_STATUS;
		}, 400);
		let api: Pagefind;
		try {
			api = await loadPagefind();
		} catch {
			renderedTerm = term;
			show(
				import.meta.env.DEV
					? "Search needs the Pagefind index, which only the production build creates. Run `deno task build`, then `deno task preview`."
					: "Search could not load. Check your connection and try again.",
			);
			return;
		}
		const response = await api.debouncedSearch(term, {}, 120);
		if (response === null || term !== latest) return;
		const limit = expanded === term ? Infinity : MAX_HITS;
		// Only hits that really hold a word of the search count, so the total
		// comes from the rows kept, never from Pagefind's loose count.
		const read = await readRelevant(
			term,
			response.results,
			toHit,
			limit,
			() => term !== latest,
		);
		if (read === undefined) return;
		const { pages, complete } = read;
		const found = withBestBet(term, pages, limit);
		renderedTerm = term;
		if (found.length === 0) {
			show(noMatchStatus(term), [FALLBACK_HIT]);
			return;
		}
		const hidden = Math.max(0, pages.length - found.length);
		show(
			statusFor(term, pages.length, found.length, complete),
			found,
			hidden,
			complete,
		);
	}

	more.addEventListener("click", async () => {
		if (more.disabled) return;
		const first = hits.length;
		expanded = latest;
		more.disabled = true;
		more.setAttribute("aria-busy", "true");
		more.textContent = "Loading…";
		await search(latest);
		// Back to the field, on the first row that was hidden.
		input.focus();
		setActive(first, true);
	});

	clear?.addEventListener("click", () => {
		input.value = "";
		syncClear();
		expanded = "";
		void search("");
		input.focus();
	});

	input.addEventListener("input", () => {
		syncClear();
		void search(input.value.trim());
	});

	input.addEventListener("keydown", (event) => {
		if (event.key === "ArrowDown" || event.key === "ArrowUp") {
			event.preventDefault();
			setActive(active + (event.key === "ArrowDown" ? 1 : -1), true);
		} else if (event.key === "Enter") {
			if (renderedTerm !== input.value.trim()) {
				event.preventDefault();
				return;
			}
			const hit = hits[active];
			if (hit === undefined) return;
			event.preventDefault();
			hit.click();
		}
	});

	syncClear();
	// Whatever was typed while this module loaded.
	if (input.value.trim() !== "") void search(input.value.trim());

	return {
		opened() {
			syncClear();
			// Start fetching the index while the reader types; `search` reports failures.
			loadPagefind().catch(() => undefined);
		},
		warm() {
			loadPagefind().catch(() => undefined);
		},
		run(term) {
			const clean = term.trim();
			input.value = clean;
			syncClear();
			if (clean === latest && clean !== "") return;
			void search(clean);
		},
	};
}
