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
	relevantHits,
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
	const idleMessage = status.textContent?.trim() ?? "";

	let hits: HTMLAnchorElement[] = [];
	let active = -1;
	let latest = "";
	// The search whose every match is listed, after "Show all".
	let expanded = "";
	// Shows "Searching…" when a search takes long enough to notice (a cold
	// index on a slow connection), never on every keystroke.
	let pending: ReturnType<typeof setTimeout> | undefined;

	function setActive(index: number): void {
		hits[active]?.setAttribute("aria-selected", "false");
		active = hits.length === 0 ? -1 : (index + hits.length) % hits.length;
		const hit = hits[active];
		if (hit === undefined) {
			input.removeAttribute("aria-activedescendant");
			return;
		}
		hit.setAttribute("aria-selected", "true");
		input.setAttribute("aria-activedescendant", hit.id);
		hit.scrollIntoView({ block: "nearest" });
	}

	function show(
		message: string,
		results: readonly SearchHit[] = [],
		hidden = 0,
	): void {
		clearTimeout(pending);
		status.textContent = message;
		more.hidden = hidden === 0;
		more.textContent = `Show all ${results.length + hidden}`;
		list.replaceChildren(...results.map(renderHit));
		hits = [...list.querySelectorAll<HTMLAnchorElement>("[role=option]")];
		input.setAttribute("aria-expanded", String(hits.length > 0));
		active = -1;
		setActive(0);
	}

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
			const section = document.createElement("span");
			section.className = "docs-search__hit-section";
			section.textContent = hit.section;
			heading.append(section);
		}
		const excerpt = document.createElement("span");
		excerpt.className = "docs-search__hit-excerpt";
		excerpt.id = `${link.id}-excerpt`;
		link.setAttribute("aria-describedby", excerpt.id);
		// Pagefind escapes the page text and adds only `<mark>` around matches.
		excerpt.innerHTML = hit.excerpt;
		link.append(heading, excerpt);
		link.addEventListener("pointermove", () => {
			if (active !== index) setActive(index);
		});
		return link;
	}

	async function search(term: string): Promise<void> {
		latest = term;
		if (term === "") {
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
		// Read twice the rows shown, so loose matches dropped below still leave a
		// full list.
		const data = await Promise.all(
			response.results.slice(0, limit * 2).map((result) => result.data()),
		);
		if (term !== latest) return;
		// Loose matches with none of the search's words don't count as results.
		const pages = relevantHits(term, data.map(toHit));
		const found = withBestBet(term, pages, limit);
		if (found.length === 0) {
			show(noMatchStatus(term), [FALLBACK_HIT]);
			return;
		}
		// Pages past the ones read are counted as Pagefind counts them.
		const unread = Math.max(0, response.results.length - data.length);
		const matches = pages.length === 0 ? 0 : pages.length + unread;
		show(
			statusFor(term, matches, found.length),
			found,
			Math.max(0, matches - found.length),
		);
	}

	more.addEventListener("click", async () => {
		const first = hits.length;
		expanded = latest;
		await search(latest);
		// Back to the field, on the first row that was hidden.
		input.focus();
		setActive(first);
	});

	input.addEventListener("input", () => {
		void search(input.value.trim());
	});

	input.addEventListener("keydown", (event) => {
		if (event.key === "ArrowDown" || event.key === "ArrowUp") {
			event.preventDefault();
			setActive(active + (event.key === "ArrowDown" ? 1 : -1));
		} else if (event.key === "Enter") {
			const hit = hits[active];
			if (hit === undefined) return;
			event.preventDefault();
			hit.click();
		}
	});

	// Whatever was typed while this module loaded.
	if (input.value.trim() !== "") void search(input.value.trim());

	return {
		opened() {
			// Start fetching the index while the reader types; `search` reports failures.
			loadPagefind().catch(() => undefined);
		},
		warm() {
			loadPagefind().catch(() => undefined);
		},
		run(term) {
			input.value = term;
			void search(term);
		},
	};
}
