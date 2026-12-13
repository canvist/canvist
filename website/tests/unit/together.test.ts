import { assertEquals } from "@std/assert";
import { FINAL, finishedRoom } from "../../src/scripts/together.ts";

Deno.test("Together demo converges to the expected merged sentence", () => {
	assertEquals(finishedRoom().text, FINAL);
});
