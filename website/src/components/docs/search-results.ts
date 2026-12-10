/**
 * What docs search lists and says, apart from the page: the best bets that
 * lead a few searches, and the status line. Kept free of the DOM so unit
 * tests can import it.
 */

/** One row in the results list. */
export interface SearchHit {
	title: string;
	section: string | undefined;
	url: string;
	excerpt: string;
}

/** The most results the list shows. */
export const MAX_HITS = 8;

/**
 * Best bets: a few searches have one right answer that word counts alone
 * don't rank first (every platform page is titled "Quick start: …", and
 * "undo" appears in more crate pages than in the History extension). When a
 * search starts like one of these, its page leads the list. The excerpts are
 * plain text.
 */
const BEST_BETS: readonly {
	readonly match: RegExp;
	readonly hit: SearchHit;
}[] = [
	{
		match: /^(quick ?start|get(ting)? started|install)/i,
		hit: {
			title: "Pick your platform",
			section: undefined,
			url: "/docs/quick-start",
			excerpt:
				"Find your platform, see what works there today, and jump to its five-minute quick start.",
		},
	},
	{
		match: /^(coll?ab|real[ -]?time|multiplayer|crdt|co-?edit)/i,
		hit: {
			title: "Collaboration",
			section: undefined,
			url: "/docs/guides/collaboration",
			excerpt:
				"Put live editors in a room, merge edits in any order, run a sync server, or use canvist Cloud.",
		},
	},
	{
		match: /^(accessib|a11y|screen ?reader|aria\b)/i,
		hit: {
			title: "Text input on the web",
			section: "Screen readers",
			url: "/docs/guides/web-input#screen-readers",
			excerpt:
				"A hidden copy of the document beside the canvas, a named textbox, and an axe audit on every change.",
		},
	},
	{
		// Anywhere in the search, so "vs tiptap" and "tiptap alternative" land here too.
		match: /\b(tiptap|remirror|prosemirror)/i,
		hit: {
			title: "Parity with TipTap and Remirror",
			section: undefined,
			url: "/docs/extensions/parity",
			excerpt:
				"Which TipTap and Remirror extensions canvist has, and what each one is called here.",
		},
	},
	{
		match:
			/^(slash( ?commands?| ?menu)?|suggest(ion|er)s?|@ ?mentions?|autocomplete)\b/i,
		hit: {
			title: "Extensions",
			section: "Mentions, hashtags, and emoji",
			url: "/docs/extensions#mentions-hashtags-and-emoji",
			excerpt:
				"One suggestion system: a trigger character starts a query, and you show your own popup at the caret with the matches.",
		},
	},
	{
		match: /^(api ?keys?|tokens?|auth(entication|orization)?|jwt)\b/i,
		hit: {
			title: "canvist Cloud Sync",
			section: "1. Mint a client token on your server",
			url: "/docs/cloud/sync#1-mint-a-client-token-on-your-server",
			excerpt:
				"Your API key stays on your server. For each user, mint a short-lived client token that covers only the documents they may open.",
		},
	},
	{
		match:
			/^(native (sync|crdt)|canvist[- ]sync|yjs|y-?websocket|hocuspocus|yrs|from ?yjs|from_yjs)/i,
		hit: {
			title: "Collaboration",
			section: "Which release has native sync",
			url: "/docs/guides/collaboration#which-release-has-native-sync",
			excerpt:
				"0.2.2 on the registries syncs through Yjs and y-websocket; canvist’s own CRDT and the canvist-sync protocol ship in the next release.",
		},
	},
	{
		match: /^(plugins?|extensions?)$/i,
		hit: {
			title: "Extensions",
			section: undefined,
			url: "/docs/concepts/extensions",
			excerpt:
				"Every feature is an extension: how they shape your editor, so you register exactly the features your app needs.",
		},
	},
	{
		match:
			/^((mobile|virtual|on[- ]?screen|soft(ware)?|touch|android) keyboards?|gboard)/i,
		hit: {
			title: "Text input on the web",
			section: undefined,
			url: "/docs/guides/web-input",
			excerpt:
				"Typing, composition and on-screen keyboards: a hidden textarea follows the caret, and Gboard’s Unidentified keys arrive through beforeinput.",
		},
	},
	{
		match:
			/^(read[- ]?only|(non[- ]?)?editable|set ?editable|disabl(e|ing) (editing|the editor|input)|lock(ed)? (the )?editor)/i,
		hit: {
			title: "Quick start: Web",
			section: "6. Read-only editors and placeholders",
			url: "/docs/quick-start/web#6-read-only-editors-and-placeholders",
			excerpt:
				"Start an editor read-only, or switch it later with setEditable; give an empty editor placeholder text.",
		},
	},
	{
		match: /^(mobile|ios|iphone|ipad|android)/i,
		hit: {
			title: "Pick your platform",
			section: undefined,
			url: "/docs/quick-start",
			excerpt:
				"iOS, Android, Flutter, React Native and the rest: see what works on each today, and open its quick start.",
		},
	},
	{
		match: /^(ime|input method|composition|preedit)/i,
		hit: {
			title: "Text input on the web",
			section: "Composition, the clipboard, and drops",
			url: "/docs/guides/web-input#composition-the-clipboard-and-drops",
			excerpt:
				"Japanese, Chinese and Korean input methods compose in place, and key bindings wait until the composition ends.",
		},
	},
	{
		match: /^(dictat|speech|voice)/i,
		hit: {
			title: "Dictation",
			section: undefined,
			url: "/docs/guides/dictation",
			excerpt:
				"Let people talk into the editor: run the dictation relay, give your app tokens, and dictate from iOS and Android.",
		},
	},
	{
		match: /^(licen[cs]e|unlicense|public domain|open ?source|free)/i,
		hit: {
			title: "Introduction",
			section: "Why canvist",
			url: "/docs#why-canvist",
			excerpt:
				"Free forever: the code is released into the public domain under the Unlicense.",
		},
	},
	{
		match: /^(pric|cost|plans?\b|billing|mads?\b)/i,
		hit: {
			title: "Plans and billing",
			section: undefined,
			url: "/docs/cloud/billing",
			excerpt:
				"What canvist Cloud costs: plans, monthly active documents, overage and conversions.",
		},
	},
	{
		// Frameworks without a page of their own: `@canvist/web` mounts on an element.
		match: /^(svelte|angular|solid|astro|qwik|preact|lit\b|ember|alpine)/i,
		hit: {
			title: "Quick start: Web",
			section: undefined,
			url: "/docs/quick-start/web",
			excerpt:
				"@canvist/web puts a live editor on any web page: give createEditor an element, from whichever framework renders it.",
		},
	},
	{
		// Desktop apps built on a web view: their windows are web pages.
		match: /^(electron|tauri|wails|neutralino)/i,
		hit: {
			title: "Quick start: Web",
			section: undefined,
			url: "/docs/quick-start/web",
			excerpt:
				"An Electron or Tauri window is a web page, so @canvist/web is its editor. For a native Rust window, see Quick start: Desktop.",
		},
	},
	{
		match: /^(road ?map|planned|what'?s next|coming soon|upcoming)/i,
		hit: {
			title: "Parity with TipTap and Remirror",
			section: "How to read the status",
			url: "/docs/extensions/parity#how-to-read-the-status",
			excerpt:
				"What ships today, what is planned and what won't ship, feature by feature, with notes on how planned features will work.",
		},
	},
	{
		match: /^(cloud )?overview$/i,
		hit: {
			title: "canvist Cloud",
			section: undefined,
			url: "/docs/cloud",
			excerpt:
				"The overview of canvist Cloud: Sync, Convert and History, their status, and how to get a project.",
		},
	},
	{
		match: /^self[- ]?host/i,
		hit: {
			title: "Self-hosting",
			section: undefined,
			url: "/docs/cloud/self-hosting",
			excerpt:
				"Run canvist Cloud's server yourself, built from the same source and Dockerfile, free, with no caps.",
		},
	},
	{
		match:
			/^(migrat(e|es|ing|ion)|upgrad(e|es|ing)|breaking( changes?)?|(headless|package) split|0\.2\.2)\b/i,
		hit: {
			title: "Pick your platform",
			section: "Upgrading from 0.2.1",
			url: "/docs/quick-start#upgrading-from-021",
			excerpt:
				"0.2.2 splits @canvist/headless into packages you pick from: what to import from @canvist/collab, @canvist/ssr, and @canvist/scene now.",
		},
	},
	{
		match: /^(undo|redo)/i,
		hit: {
			title: "Extensions",
			section: "History",
			url: "/docs/extensions#history",
			excerpt:
				"Undo and redo: the commands and the keys (Mod-z, Mod-Shift-z, Mod-y).",
		},
	},
	{
		match: /^(node(\.?js)?|deno|bun|(cloudflare )?workers?|server)$/i,
		hit: {
			title: "Quick start: TypeScript",
			section: undefined,
			url: "/docs/quick-start/server-typescript",
			excerpt:
				"Add canvist to a Node, Deno, Bun, or Workers project, then load, edit, and export a document with typed commands.",
		},
	},
	{
		// "word" alone or "word files", not "word count" (Character count).
		match: /^(pdf|docx\b|word( ?doc(ument)?s?| files?)?$|conver)/i,
		hit: {
			title: "canvist Cloud Convert",
			section: undefined,
			url: "/docs/cloud/convert",
			excerpt:
				"Convert between JSON, HTML, Markdown, and plain text with one HTTP call. PDF and Word files aren't supported.",
		},
	},
	{
		match:
			/^((upload(ing)?|insert(ing)?|add(ing)?|embed(ding)?)( an?)? )?(images?|pictures?|photos?|videos?|youtube|audio|media|attachments?|files?)( (uploads?|uploading))?$/i,
		hit: {
			title: "Extensions",
			section: "Media",
			url: "/docs/extensions#media",
			excerpt:
				"Images, YouTube and Twitch videos, audio, and file attachments: atomic blocks whose attributes say what to show.",
		},
	},
	{
		match: /^(spell|spelling)/i,
		hit: {
			title: "Parity with TipTap and Remirror",
			section: "Spellcheck",
			url: "/docs/extensions/parity#spellcheck",
			excerpt:
				"No spelling underlines yet: a canvas holds no text for the browser to check. Autocorrect, suggestions, and dictation still work.",
		},
	},
	{
		match: /^(rtl|bidi|right[ -]?to[ -]?left|arabic|hebrew|i18n)/i,
		hit: {
			title: "Parity with TipTap and Remirror",
			section: "Editing behaviour",
			url: "/docs/extensions/parity#editing-behaviour",
			excerpt:
				"Bidirectional text is built in: layout runs the Unicode bidi algorithm on each block, and a block's direction can be set by hand.",
		},
	},
	{
		match: /^(word|character|char) ?counts?\b/i,
		hit: {
			title: "Extensions",
			section: "Character count",
			url: "/docs/extensions#character-count",
			excerpt:
				"Counts characters and words, and with a limit, refuses edits that would take the document past it.",
		},
	},
	{
		match:
			/^(on ?(change|update)|subscribe|events?|listen(ers?|ing)?|change (events?|listeners?)|watch (for )?changes)\b/i,
		hit: {
			title: "Browser API reference",
			section: "Editor",
			url: "/docs/reference/web-api#editor",
			excerpt:
				"editor.subscribe(listener) calls back after every change to the document, the selection, focus, or editable, and returns an unsubscribe function.",
		},
	},
	{
		match:
			/^(get ?(json|html|text|markdown)|to ?(json|html|markdown)|export|serial|save|stor(e|ing) (documents?|content)|set ?content)/i,
		hit: {
			title: "Import and export",
			section: "Export",
			url: "/docs/guides/import-export#export",
			excerpt:
				"Read a document as ProseMirror JSON, HTML, Markdown, or text with export, and load it back with setContent.",
		},
	},
	{
		// "markdown to html", "html → json": the editor converts, no service needed.
		match:
			/^(html|markdown|md|json|(plain )?text) ?(to|into|→|->|>) ?(html|markdown|md|json|(plain )?text)\b/i,
		hit: {
			title: "Import and export",
			section: undefined,
			url: "/docs/guides/import-export",
			excerpt:
				"Load HTML, Markdown, ProseMirror JSON, or text into a document and export it as any of the others, in the browser or on your server.",
		},
	},
	{
		match:
			/^((custom|create|write|build|make|new|own)( an?| your( own)?)? (extensions?|plugins?|nodes?|marks?)|extension api)\b/i,
		hit: {
			title: "Build your own editor",
			section: "Add your own extension",
			url: "/docs/extensions/build-your-own-editor#add-your-own-extension",
			excerpt:
				"When the catalogue doesn't have what you need, write an extension in Rust: a command, a keyboard shortcut, and a typed handle.",
		},
	},
	{
		match: /^(browsers?( support)?|safari|firefox|chrom(e|ium)|edge)\b/i,
		hit: {
			title: "Quick start: Web",
			section: undefined,
			url: "/docs/quick-start/web",
			excerpt:
				"@canvist/web works in Chromium, Firefox, and Safari, and its tests run in all three on every change.",
		},
	},
	{
		// Other editors people compare canvist with, and comparison searches. Last,
		// so "ios vs android" still finds its platform first.
		match:
			/\b(lexical|slate(js)?|quill(js)?|ck ?editor|editor\.?js|draft\.?js|lexxy|vs\.?|versus|alternatives?|compar(e|ed|ison))\b/i,
		hit: {
			title: "Introduction",
			section: "Why canvist",
			url: "/docs#why-canvist",
			excerpt:
				"How canvist differs from contenteditable editors: one Rust core paints every pixel, on every platform, with typed APIs.",
		},
	},
];

/** What a search that finds nothing offers instead: the platform picker. */
export const FALLBACK_HIT: SearchHit = {
	title: "Pick your platform",
	section: undefined,
	url: "/docs/quick-start",
	excerpt:
		"Find your platform, see what works there today, and jump to its five-minute quick start.",
};

/** What the status line says while a search waits for its results. */
export const PENDING_STATUS = "Searching…";

/**
 * A search excerpt without relative file paths ("../../examples/react-native/…"),
 * which readmes link and run but read as noise in a result.
 */
export function cleanExcerpt(excerpt: string): string {
	return excerpt
		.replace(
			/(?<![\w/>])(?:\.\.?\/)+(?:[\w.@-]|<\/?mark>)+(?:\/(?:[\w.@-]|<\/?mark>)+)*\/?/g,
			"",
		)
		.replace(/\(\s*\)|\[\s*\]/g, "")
		.replace(/[ \t]{2,}/g, " ")
		.trim();
}

/** The status line when nothing in the docs matches `term`. */
export function noMatchStatus(term: string): string {
	return `Nothing in the docs mentions “${term}”. Start from Pick your platform, or try another word.`;
}

/** The best bet for `term`, if it has one. */
export function bestBetFor(term: string): SearchHit | undefined {
	return BEST_BETS.find((candidate) => candidate.match.test(term))?.hit;
}

/**
 * The results, led by the best bet for `term` when there is one, and cut to
 * `limit` rows.
 */
export function withBestBet(
	term: string,
	hits: readonly SearchHit[],
	limit = MAX_HITS,
): SearchHit[] {
	const bet = bestBetFor(term);
	if (bet === undefined) return hits.slice(0, limit);
	const page = bet.url.split("#")[0];
	const rest = hits.filter((hit) => hit.url.split("#")[0] !== page);
	return [bet, ...rest].slice(0, limit);
}

function words(text: string): string[] {
	return text
		.replace(/<[^>]*>/g, " ")
		.toLowerCase()
		.split(/[^\p{L}\p{N}]+/u)
		.filter((word) => word !== "");
}

/** Endings that make a longer search word a form of a shorter page word. */
const INFLECTION = /^(s|es|e?d|[a-z]?ing|e?rs?|ions?|ly)$/;

/**
 * Whether search word `want` and page word `word` are forms of one word.
 * Pagefind matches loosely (stems, prefixes, typos), so a nonsense search
 * like "zzqx" can still "match" a stray "z", and "getHTML" matches "get".
 * They count when the page word starts with most of the search word (all but
 * its last two letters, at least four, so "colab" doesn't find "column"), when the search word is the page
 * word plus an inflection ("running" for "run", "extensions" for
 * "extension"), or when both share a stem of five letters or more that each
 * passes by at most three ("collaborating" and "collaborate").
 */
function sameWord(want: string, word: string): boolean {
	const head = Math.max(Math.min(4, want.length), want.length - 2);
	if (word.startsWith(want.slice(0, head))) {
		return true;
	}
	if (
		word.length >= 3 && want.startsWith(word) &&
		INFLECTION.test(want.slice(word.length))
	) {
		return true;
	}
	let shared = 0;
	while (shared < want.length && want[shared] === word[shared]) shared++;
	return shared >= 5 && shared >= want.length - 3 &&
		shared >= word.length - 3;
}

/**
 * The hits that really contain a word of `term`, in their order. The rest are
 * Pagefind's loose matches, which read as noise ("pricing" finding a formula
 * on the maths page, "accessibility" finding "access" on the Cloud page).
 */
export function relevantHits(
	term: string,
	hits: readonly SearchHit[],
): SearchHit[] {
	const wanted = words(term).filter((want) => want.length >= 2);
	if (wanted.length === 0) return [];
	return hits.filter((hit) => {
		const found = words(`${hit.title} ${hit.section ?? ""} ${hit.excerpt}`);
		return wanted.some((want) => found.some((word) => sameWord(want, word)));
	});
}

/** Whether any hit really contains a word of `term`. */
export function hasWordMatch(
	term: string,
	hits: readonly SearchHit[],
): boolean {
	return relevantHits(term, hits).length > 0;
}

/** A Pagefind result whose page data loads on request. */
export interface LazyResult<T> {
	data(): Promise<T>;
}

/** How many Pagefind results `readRelevant` loads at a time. */
export const READ_BATCH = 16;

/**
 * Reads Pagefind's results in order, a batch at a time, keeping only the
 * hits that really contain a word of `term`, until more than `want` are kept
 * or the results run out. Pagefind's own count includes loose matches the
 * filter drops ("editable" counted 52 pages, of which 3 hold the word), so
 * the count shown comes from what is kept: exact when `complete`, otherwise
 * a lower bound. Returns `undefined` when `stale()` says a newer search began.
 */
export async function readRelevant<T>(
	term: string,
	results: readonly LazyResult<T>[],
	toHit: (data: T) => SearchHit,
	want: number,
	stale: () => boolean = () => false,
	batch = READ_BATCH,
): Promise<{ pages: SearchHit[]; complete: boolean } | undefined> {
	const pages: SearchHit[] = [];
	let read = 0;
	while (read < results.length && pages.length <= want) {
		const next = results.slice(read, read + batch);
		const data = await Promise.all(next.map((result) => result.data()));
		if (stale()) return undefined;
		read += next.length;
		pages.push(...relevantHits(term, data.map(toHit)));
	}
	return { pages, complete: read >= results.length };
}

/**
 * What the status line says about a search: how many pages match, and, when
 * the list stops short of them, how many it shows. When not every result was
 * read (`exact` false), `matches` is only a lower bound, so the line says
 * "More than" the rows shown instead of guessing a total.
 */
export function statusFor(
	term: string,
	matches: number,
	shown: number,
	exact = true,
): string {
	const count = Math.max(matches, shown);
	if (!exact && count > shown) {
		return `More than ${shown} pages match “${term}”. Showing the top ${shown}.`;
	}
	const pages = `${count} ${
		count === 1 ? "page matches" : "pages match"
	} “${term}”.`;
	return count > shown ? `${pages} Showing the top ${shown}.` : pages;
}
