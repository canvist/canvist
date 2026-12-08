import { assertEquals } from "@std/assert";
import { searchOnArrival } from "../../src/components/docs/search-arrival.ts";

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
