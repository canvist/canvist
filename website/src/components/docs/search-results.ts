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
		match: /^(collab|real[ -]?time|multiplayer|crdt|co-?edit)/i,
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
		match: /^(tiptap|remirror|prosemirror)/i,
		hit: {
			title: "Parity with TipTap and Remirror",
			section: undefined,
			url: "/docs/extensions/parity",
			excerpt:
				"Which TipTap and Remirror extensions canvist has, and what each one is called here.",
		},
	},
	{
		match: /^(yjs|y-?websocket|hocuspocus|yrs)/i,
		hit: {
			title: "Collaboration",
			section: undefined,
			url: "/docs/guides/collaboration",
			excerpt:
				"canvist documents use their own CRDT and the canvist-sync protocol: put editors in a room, run a sync server, or use canvist Cloud.",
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
			/^(images?|pictures?|photos?|videos?|youtube|audio|media|attachments?)$/i,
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
		match: /^(rtl|bidi|right[ -]?to[ -]?left|arabic|hebrew)/i,
		hit: {
			title: "Parity with TipTap and Remirror",
			section: "Editing behaviour",
			url: "/docs/extensions/parity#editing-behaviour",
			excerpt:
				"Bidirectional text is built in: layout runs the Unicode bidi algorithm on each block, and a block's direction can be set by hand.",
		},
	},
];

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

/**
 * Whether any hit really contains a word of `term`. Pagefind matches loosely
 * (stems, prefixes, typos), so a nonsense search like "zzqx" can still
 * "match" a stray "z". A hit counts when one of its words starts with most
 * of a search word (all but its last two letters, at least three), or is a
 * stem of three or more letters that a search word starts with.
 */
export function hasWordMatch(
	term: string,
	hits: readonly SearchHit[],
): boolean {
	const wanted = words(term);
	if (wanted.length === 0) return false;
	return hits.some((hit) => {
		const found = words(`${hit.title} ${hit.section ?? ""} ${hit.excerpt}`);
		return wanted.some((want) => {
			const head = want.slice(0, Math.max(3, want.length - 2));
			return found.some((word) =>
				word.startsWith(head) ||
				(word.length >= 3 && want.startsWith(word))
			);
		});
	});
}

/**
 * What the status line says about a search: how many pages match, and, when
 * the list stops short of them, how many it shows.
 */
export function statusFor(
	term: string,
	matches: number,
	shown: number,
): string {
	const count = Math.max(matches, shown);
	const pages = `${count} ${
		count === 1 ? "page matches" : "pages match"
	} “${term}”.`;
	return count > shown ? `${pages} Showing the top ${shown}.` : pages;
}
