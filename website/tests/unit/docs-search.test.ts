import { assertEquals } from "@std/assert";
import { searchOnArrival } from "../../src/components/docs/search-arrival.ts";
import {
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
	for (const term of ["pdf", "docx", "Word", "convert"]) {
		assertEquals(page(term), "/docs/cloud/convert", term);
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
