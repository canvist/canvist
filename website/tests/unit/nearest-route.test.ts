/// <reference lib="dom" />
import { assertEquals } from "@std/assert";
import {
	editDistance,
	isExternal,
	nearestRoute,
} from "../../src/lib/nearest-route.ts";
import {
	nextDistinctPosition,
	sliderToMads,
} from "../../src/scripts/pricing.ts";

const routes = [
	["/", "the home page"],
	["/pricing", "Pricing"],
	["/services", "Services"],
	["/services/sync", "Sync"],
	["/services/convert", "Convert"],
	["/playground", "the playground"],
	["/docs", "Introduction"],
	["/docs/guides/collaboration", "Collaboration"],
	["/docs/guides/performance", "Performance"],
	["/docs/quick-start/react", "React"],
] as const;

Deno.test("editDistance counts single edits", () => {
	assertEquals(editDistance("colaboration", "collaboration"), 1);
	assertEquals(editDistance("pricng", "pricing"), 1);
	assertEquals(editDistance("abc", "abc"), 0);
});

Deno.test("nearestRoute offers the page a typo meant", () => {
	assertEquals(
		nearestRoute("/docs/guides/colaboration", routes)?.[1],
		"Collaboration",
	);
	assertEquals(nearestRoute("/pricng", routes)?.[1], "Pricing");
	assertEquals(
		nearestRoute("/docs/collaboration/", routes)?.[1],
		"Collaboration",
	);
	assertEquals(nearestRoute("/plaground", routes)?.[1], "the playground");
});

Deno.test("nearestRoute allows short typos and shorthand in the same folder", () => {
	assertEquals(nearestRoute("/services/synk", routes)?.[1], "Sync");
	assertEquals(nearestRoute("/plygrnd", routes)?.[1], "the playground");
	assertEquals(nearestRoute("/docs/guides/perf", routes), undefined);
	// A short name in another folder is still too far to guess.
	assertEquals(nearestRoute("/synk", routes), undefined);
});

Deno.test("nearestRoute offers nothing for a short or distant miss", () => {
	assertEquals(nearestRoute("/docs/nope", routes), undefined);
	assertEquals(nearestRoute("/docs/reactor-core", routes), undefined);
	assertEquals(nearestRoute("/", routes), undefined);
});

Deno.test("nearestRoute keeps docs misses inside the docs", () => {
	assertEquals(nearestRoute("/docs/pricing", routes), undefined);
});

Deno.test("nextDistinctPosition skips steps that name the same count", () => {
	for (const start of [0, 300, 733, 999]) {
		const up = nextDistinctPosition(start, 1);
		if (up !== undefined) {
			assertEquals(sliderToMads(up) !== sliderToMads(start), true);
			for (let p = start + 1; p < up; p++) {
				assertEquals(sliderToMads(p), sliderToMads(start));
			}
		}
	}
	assertEquals(nextDistinctPosition(1000, 1), undefined);
	assertEquals(nextDistinctPosition(0, -1), undefined);
});

Deno.test("nearestRoute sends /docs/api to the editor's API docs, not the Cloud API", () => {
	const docs = [
		["/docs/cloud/api", "the canvist Cloud API reference"],
		["/docs/reference", "API docs and changelog"],
		["/docs/reference/web-api", "Browser API"],
	] as const;
	assertEquals(nearestRoute("/docs/api", docs)?.[0], "/docs/reference/web-api");
	assertEquals(
		nearestRoute("/docs/API/", docs)?.[0],
		"/docs/reference/web-api",
	);
	assertEquals(nearestRoute("/docs/apis", docs)?.[0], "/docs/reference");
	// Without the editor's page, the near miss still stands.
	assertEquals(nearestRoute("/docs/api", [docs[0]])?.[0], "/docs/cloud/api");
});

Deno.test("nearestRoute answers common addresses through the alias table", () => {
	const site = [
		["/services", "Services"],
		["/changelog", "the changelog"],
		["/docs/quick-start", "Pick your platform"],
		["/docs/cloud/self-hosting", "Self-hosting"],
		["/docs/guides/collaboration", "Collaboration"],
	] as const;
	for (const path of ["/docs/getting-started", "/install", "/download"]) {
		assertEquals(nearestRoute(path, site)?.[0], "/docs/quick-start");
	}
	assertEquals(nearestRoute("/docs/changelog", site)?.[0], "/changelog");
	assertEquals(
		nearestRoute("/docs/self-host", site)?.[0],
		"/docs/cloud/self-hosting",
	);
	assertEquals(nearestRoute("/docs/guides/colab", site)?.[1], "Collaboration");
	assertEquals(nearestRoute("/roadmap", site)?.[0], "/services");
	for (
		const path of ["/collab", "/colab", "/collaboration", "/docs/guides/collab"]
	) {
		assertEquals(nearestRoute(path, site)?.[1], "Collaboration");
	}
	// A page alias with its own title names what the visitor asked for.
	for (const path of ["/cloud", "/services/cloud"]) {
		assertEquals(nearestRoute(path, site), ["/services", "canvist Cloud"]);
	}
	for (const path of ["/login", "/signup", "/dashboard"]) {
		assertEquals(nearestRoute(path, site), [
			"/services",
			"canvist Cloud early access",
		]);
	}
	// A section target keeps its anchor and names the section.
	for (const path of ["/docs/upgrade", "/docs/migration/"]) {
		assertEquals(nearestRoute(path, site), [
			"/docs/quick-start#upgrading-from-021",
			"Upgrading from 0.2.1",
		]);
	}
	// Without the page it points into, an alias offers nothing it can't keep.
	assertEquals(nearestRoute("/docs/upgrade", [site[0]]), undefined);
});

Deno.test("a TipTap-style extension address lands on its catalogue section", () => {
	const extensions = [
		["table", "Table"],
		["task-list", "Task list"],
		["mathematics", "Mathematics"],
	] as const;
	assertEquals(nearestRoute("/docs/extensions/table", routes, extensions), [
		"/docs/extensions#table",
		"the Table extension",
	]);
	for (
		const path of [
			"/docs/extensions/tables",
			"/docs/extensions/extension-table",
		]
	) {
		assertEquals(
			nearestRoute(path, routes, extensions)?.[0],
			"/docs/extensions#table",
		);
	}
	assertEquals(
		nearestRoute("/docs/extensions/task_list", routes, extensions)?.[0],
		"/docs/extensions#task-list",
	);
	// A name the catalogue doesn't have still lands on the catalogue.
	assertEquals(
		nearestRoute("/docs/extensions/collaboration-cursor", routes, extensions),
		[
			"/docs/extensions",
			"the extension catalogue",
		],
	);
});

Deno.test("pricing in the docs goes to the billing guide", () => {
	const docs = [...routes, [
		"/docs/cloud/billing",
		"Plans and billing",
	]] as const;
	for (
		const path of ["/docs/cloud/pricing", "/docs/pricing", "/docs/billing"]
	) {
		assertEquals(nearestRoute(path, docs)?.[0], "/docs/cloud/billing");
	}
});

Deno.test("enterprise, contact and security addresses get an answer", () => {
	assertEquals(nearestRoute("/enterprise", routes), [
		"/pricing",
		"the Enterprise plan",
	]);
	// Off-site answers need no route of their own.
	assertEquals(nearestRoute("/contact", routes), [
		"mailto:support@canvist.dev",
		"support@canvist.dev",
	]);
	assertEquals(
		nearestRoute("/security", routes)?.[0],
		"https://github.com/canvist/canvist/security/policy",
	);
	assertEquals(isExternal("mailto:support@canvist.dev"), true);
	assertEquals(isExternal("/pricing"), false);
});
