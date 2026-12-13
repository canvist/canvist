import type { APIRoute } from "astro";
import { EXAMPLES } from "../../playground/examples.ts";
import { compile } from "../../sandbox/compile.ts";
import type { Compiled } from "../../sandbox/protocol.ts";

/**
 * Precompiled JavaScript for all built-in playground examples, fetched lazily
 * only when the visitor switches away from the default example so unmodified
 * examples run without downloading Sucrase.
 */
export const GET: APIRoute = async () => {
	const compiled: Record<string, Compiled> = {};
	for (const example of EXAMPLES) {
		if (example.server !== undefined) {
			compiled[`${example.id}/server.ts`] = await compile(
				example.server.replace(/\n$/, ""),
			);
		}
		if (example.client !== undefined) {
			compiled[`${example.id}/client.ts`] = await compile(
				example.client.replace(/\n$/, ""),
			);
		}
	}
	return new Response(JSON.stringify(compiled), {
		headers: { "content-type": "application/json; charset=utf-8" },
	});
};
