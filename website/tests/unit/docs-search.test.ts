import { assertEquals } from "@std/assert";
import { searchOnArrival } from "../../src/components/docs/search-arrival.ts";
import {
	bestBetFor,
	cleanExcerpt,
	FALLBACK_HIT,
	hasWordMatch,
	MAX_HITS,
	noMatchStatus,
	readRelevant,
	relevantHits,
	statusFor,
	withBestBet,
} from "../../src/components/docs/search-results.ts";

Deno.test("a link can open docs search, empty or with a query", () => {
	assertEquals(searchOnArrival("#search", ""), "");
	assertEquals(searchOnArrival("#search=history", ""), "history");
	assertEquals(searchOnArrival("#search=quick%20start", ""), "quick start");
	assertEquals(searchOnArrival("#search=web+input", ""), "web input");
	assertEquals(searchOnArrival("", "?search"), "");
	assertEquals(searchOnArrival("", "?search=undo"), "undo");
	assertEquals(searchOnArrival("#search=%E0%A4%A", ""), "%E0%A4%A");
	assertEquals(searchOnArrival("#why-canvist", ""), undefined);
	assertEquals(searchOnArrival("", "?q=x"), undefined);
});

Deno.test("a cut-short result list says how many it shows", () => {
	assertEquals(
		statusFor("collab", 46, 8),
		"46 pages match “collab”. Showing the top 8.",
	);
	assertEquals(statusFor("undo", 3, 3), "3 pages match “undo”.");
	assertEquals(statusFor("bidi", 0, 1), "1 page matches “bidi”.");
	assertEquals(
		statusFor("editor", 9, 8, false),
		"More than 8 pages match “editor”. Showing the top 8.",
	);
});

Deno.test("the count comes from the rows kept, not Pagefind's loose count", async () => {
	const page = (title: string) => ({
		data: () => Promise.resolve({ title, url: `/docs/${title}`, excerpt: "" }),
	});
	const toHit = (data: { title: string; url: string; excerpt: string }) => ({
		...data,
		section: undefined,
	});
	// 52 loose matches, of which only 3 hold the word: the count is 3, exact.
	const loose = [
		page("editable"),
		...Array.from({ length: 30 }, (_, i) => page(`edit-${i}`)),
		page("editable-a"),
		...Array.from({ length: 19 }, (_, i) => page(`other-${i}`)),
		page("editable-b"),
	];
	const few = await readRelevant("editable", loose, toHit, MAX_HITS);
	assertEquals(few?.pages.length, 3);
	assertEquals(few?.complete, true);
	// Many real matches: reading stops once more than the limit are kept.
	const many = Array.from({ length: 60 }, (_, i) => page(`editor ${i}`));
	const some = await readRelevant("editor", many, toHit, MAX_HITS);
	assertEquals(some?.complete, false);
	assertEquals((some?.pages.length ?? 0) > MAX_HITS, true);
	// A newer search makes the read stop.
	assertEquals(
		await readRelevant("editor", many, toHit, 8, () => true),
		undefined,
	);
});

Deno.test("best bets send common words to the page that answers them", () => {
	const page = (term: string) => withBestBet(term, [])[0]?.url;
	for (
		const term of [
			"node",
			"Node.js",
			"deno",
			"bun",
			"workers",
			"Cloudflare Workers",
			"server",
		]
	) {
		assertEquals(page(term), "/docs/quick-start/server-typescript", term);
	}
	for (
		const term of [
			"pdf",
			"docx",
			"Word",
			"word files",
			"Word documents",
			"convert",
			"conversion",
		]
	) {
		assertEquals(page(term), "/docs/cloud/convert", term);
	}
	// "word count" is about counting (Character count), not Word files;
	// "documents" isn't .doc.
	assertEquals(page("word count"), "/docs/extensions#character-count");
	assertEquals(page("documents"), undefined);
	for (
		const term of ["image", "images", "video", "YouTube", "media", "audio"]
	) {
		assertEquals(page(term), "/docs/extensions#media", term);
	}
	for (const term of ["spell", "spellcheck", "spelling"]) {
		assertEquals(page(term), "/docs/extensions/parity#spellcheck", term);
	}
	for (const term of ["rtl", "bidi", "right-to-left", "right to left"]) {
		assertEquals(page(term), "/docs/extensions/parity#editing-behaviour", term);
	}
	// Words that only start like a runtime keep Pagefind's own ranking.
	assertEquals(page("nodes"), undefined);
	assertEquals(page("server-side rendering"), undefined);
	// Convert's excerpt is honest about what it can't read.
	assertEquals(
		/PDF and Word files aren't supported/.test(
			withBestBet("pdf", [])[0]?.excerpt ?? "",
		),
		true,
	);
});

Deno.test("the list is cut to eight unless every match is asked for", () => {
	const hits = Array.from({ length: 20 }, (_, index) => ({
		title: `Page ${index}`,
		section: undefined,
		url: `/docs/page-${index}`,
		excerpt: "collaboration",
	}));
	assertEquals(withBestBet("zebra", hits).length, MAX_HITS);
	assertEquals(withBestBet("zebra", hits, Infinity).length, 20);
	assertEquals(withBestBet("collab", hits, Infinity).length, 21);
});

Deno.test("a search only reports pages that hold one of its words", () => {
	const hit = (excerpt: string, title = "Extensions") => ({
		title,
		section: undefined,
		url: "/docs/extensions",
		excerpt,
	});
	// A stray "z" from Mod-Shift-z is not a match for "zzqx".
	assertEquals(
		hasWordMatch("zzqx", [hit("Redo: <mark>Mod-Shift-z</mark>.")]),
		false,
	);
	assertEquals(
		hasWordMatch("collab", [hit("Real-time <mark>collaboration</mark>")]),
		true,
	);
	// Stems count: "running" finds a page that says "run".
	assertEquals(
		hasWordMatch("running", [hit("<mark>Run</mark> the server")]),
		true,
	);
	// A plural or other ending still counts.
	assertEquals(
		hasWordMatch("extensions", [hit("", "Extension catalogue")]),
		true,
	);
	assertEquals(hasWordMatch("", [hit("anything")]), false);
});

Deno.test("comparison, suggestion and token searches have a best bet", () => {
	const url = (term: string) => bestBetFor(term)?.url;
	assertEquals(url("vs tiptap"), "/docs/extensions/parity");
	assertEquals(url("tiptap alternative"), "/docs/extensions/parity");
	assertEquals(url("lexical"), "/docs#why-canvist");
	assertEquals(url("slate vs canvist"), "/docs#why-canvist");
	assertEquals(url("quill"), "/docs#why-canvist");
	assertEquals(url("ios vs android"), "/docs/quick-start");
	assertEquals(
		url("slash command"),
		"/docs/extensions#mentions-hashtags-and-emoji",
	);
	assertEquals(
		url("suggestions"),
		"/docs/extensions#mentions-hashtags-and-emoji",
	);
	assertEquals(
		url("api key"),
		"/docs/cloud/sync#1-mint-a-client-token-on-your-server",
	);
	assertEquals(url("pricing"), "/docs/cloud/billing");
	assertEquals(url("design tokens"), undefined);
	assertEquals(url("word count"), "/docs/extensions#character-count");
});

Deno.test("change events, export, custom extensions and browsers have a best bet", () => {
	const url = (term: string) => bestBetFor(term)?.url;
	for (
		const term of [
			"on change",
			"onChange",
			"subscribe",
			"events",
			"listen for changes",
		]
	) {
		assertEquals(url(term), "/docs/reference/web-api#editor", term);
	}
	for (const term of ["getJSON", "getHTML", "export", "save", "setContent"]) {
		assertEquals(url(term), "/docs/guides/import-export#export", term);
	}
	for (
		const term of [
			"custom extension",
			"create extension",
			"write your own extension",
		]
	) {
		assertEquals(
			url(term),
			"/docs/extensions/build-your-own-editor#add-your-own-extension",
			term,
		);
	}
	assertEquals(url("browser support"), "/docs/quick-start/web");
	assertEquals(url("safari"), "/docs/quick-start/web");
	assertEquals(url("extensions"), "/docs/concepts/extensions");
	assertEquals(url("eventual consistency"), undefined);
});

Deno.test("conversions, upgrades, uploads, web-view apps and self-hosting have a best bet", () => {
	const url = (term: string) => bestBetFor(term)?.url;
	for (
		const term of [
			"markdown to html",
			"html to markdown",
			"json to html",
			"text to json",
			"md -> html",
		]
	) {
		assertEquals(url(term), "/docs/guides/import-export", term);
	}
	for (
		const term of [
			"migrate",
			"migrating",
			"upgrade",
			"upgrading",
			"breaking changes",
			"headless split",
			"0.2.2",
		]
	) {
		assertEquals(url(term), "/docs/quick-start#upgrading-from-021", term);
	}
	// A migration from another editor still finds the parity page first.
	assertEquals(url("migrate from tiptap"), "/docs/extensions/parity");
	for (
		const term of [
			"image",
			"upload image",
			"insert image",
			"add an image",
			"image upload",
			"file upload",
		]
	) {
		assertEquals(url(term), "/docs/extensions#media", term);
	}
	assertEquals(url("electron"), "/docs/quick-start/web");
	assertEquals(url("tauri"), "/docs/quick-start/web");
	for (const term of ["self host", "self-host", "selfhosting"]) {
		assertEquals(url(term), "/docs/cloud/self-hosting", term);
	}
	assertEquals(url("overview"), "/docs/cloud");
	assertEquals(url("Cloud overview"), "/docs/cloud");
	// Still the Cloud service when the search names it.
	assertEquals(url("convert markdown to html"), "/docs/cloud/convert");
	assertEquals(url("imagery"), undefined);
});

Deno.test("a search with no match offers the platform picker", () => {
	assertEquals(
		noMatchStatus("zzqx"),
		"Nothing in the docs mentions “zzqx”. Start from Pick your platform, or try another word.",
	);
	assertEquals(FALLBACK_HIT.url, "/docs/quick-start");
});

Deno.test("a loose match that shares only a prefix with a search word is not a result", () => {
	const hit = (title: string, excerpt: string) => ({
		title,
		section: undefined,
		url: `/docs/${title.toLowerCase().replace(/\W+/g, "-")}`,
		excerpt,
	});
	const cloud = hit(
		"canvist Cloud",
		"<mark>Get</mark> started with an API key",
	);
	const maths = hit("Extension catalogue", "A <mark>price</mark> of x²");
	const access = hit("canvist Cloud", "API <mark>access</mark> for your team");
	const web = hit("Web API", "Read it with <mark>getHTML</mark>()");
	assertEquals(relevantHits("getHTML", [cloud, web]), [web]);
	assertEquals(relevantHits("pricing", [maths]), []);
	assertEquals(relevantHits("accessibility", [access]), []);
	// Forms of one word still count.
	const collab = hit("Collaboration", "Two people <mark>collaborate</mark>");
	assertEquals(relevantHits("collaborating", [collab]), [collab]);
	assertEquals(relevantHits("saves", [hit("Save", "")]).length, 1);
});

Deno.test("colab, roadmap and getting started have a best bet", () => {
	const url = (term: string) => bestBetFor(term)?.url;
	assertEquals(url("colab"), "/docs/guides/collaboration");
	assertEquals(url("collab"), "/docs/guides/collaboration");
	assertEquals(
		url("roadmap"),
		"/docs/extensions/parity#how-to-read-the-status",
	);
	assertEquals(
		url("what's next"),
		"/docs/extensions/parity#how-to-read-the-status",
	);
	assertEquals(url("getting started"), "/docs/quick-start");
	assertEquals(url("get started"), "/docs/quick-start");
});

Deno.test("a short search word needs four letters in common", () => {
	const hit = (excerpt: string) => ({
		title: "Extension catalogue",
		section: undefined,
		url: "/docs/extensions",
		excerpt,
	});
	assertEquals(relevantHits("colab", [hit("A <mark>column</mark>")]), []);
	assertEquals(relevantHits("run", [hit("<mark>Run</mark> it")]).length, 1);
	assertEquals(relevantHits("undo", [hit("<mark>Undo</mark> it")]).length, 1);
});

Deno.test("native sync, Yjs and y-websocket searches land on the release note", () => {
	for (
		const term of [
			"native sync",
			"yjs",
			"y-websocket",
			"fromYjs",
			"canvist-sync",
			"yrs",
		]
	) {
		assertEquals(
			bestBetFor(term)?.url,
			"/docs/guides/collaboration#which-release-has-native-sync",
			term,
		);
	}
	assertEquals(bestBetFor("collab")?.url, "/docs/guides/collaboration");
	assertEquals(
		bestBetFor("react native")?.url ===
			"/docs/guides/collaboration#which-release-has-native-sync",
		false,
	);
});

Deno.test("excerpts drop relative file paths", () => {
	assertEquals(
		cleanExcerpt(
			"the example in Release ../../examples/<mark>react</mark>-native/e2e/test.sh ios on a simulator",
		),
		"the example in Release ios on a simulator",
	);
	assertEquals(
		cleanExcerpt("see (../../examples/react-native) for setup"),
		"see for setup",
	);
	assertEquals(cleanExcerpt("a/b and 1/2 stay"), "a/b and 1/2 stay");
});

Deno.test("read-only, keyboard and i18n searches reach their answers", () => {
	const page = (term: string) => withBestBet(term, [])[0]?.url;
	for (const term of ["readonly", "read-only", "editable", "disable editing"]) {
		assertEquals(
			page(term),
			"/docs/quick-start/web#6-read-only-editors-and-placeholders",
			term,
		);
	}
	for (const term of ["mobile keyboard", "virtual keyboard", "gboard"]) {
		assertEquals(page(term), "/docs/guides/web-input", term);
	}
	// "mobile" alone still picks a platform.
	assertEquals(page("mobile"), "/docs/quick-start");
	for (const term of ["i18n", "rtl", "bidi"]) {
		assertEquals(page(term), "/docs/extensions/parity#editing-behaviour", term);
	}
});
