import type { APIRoute } from "astro";
import { getCollection } from "astro:content";
import { services } from "../data/services.ts";
import {
	buildDocsNav,
	flatten,
	readSummary,
	SUMMARY_PATH,
} from "../lib/docs-nav.ts";
import { repoPath } from "../lib/paths.ts";
import { readmeDocsPath } from "../lib/rehype-docs-links.ts";

function escapeXml(value: string): string {
	return value
		.replace(/&/g, "&amp;")
		.replace(/</g, "&lt;")
		.replace(/>/g, "&gt;")
		.replace(/"/g, "&quot;")
		.replace(/'/g, "&apos;");
}

/** Static XML sitemap covering every public route (excluding /admin, /404, and /sandbox/frame). */
export const GET: APIRoute = async ({ site }) => {
	if (site === undefined) {
		throw new Error("sitemap.xml needs `site` set in astro.config.ts");
	}
	const book = (await getCollection("docs")).map((entry) => ({
		path: entry.id,
		source: `docs/src/${entry.id}`,
		body: entry.body ?? "",
	}));
	const readmes = (await getCollection("readmes")).map((entry) => {
		const path = readmeDocsPath(entry.id);
		if (path === undefined) {
			throw new Error(`${entry.id} is not a crate or package readme`);
		}
		return { path, source: entry.id, body: entry.body ?? "" };
	});
	const nav = buildDocsNav(
		[...book, ...readmes],
		readSummary(repoPath("docs/src", SUMMARY_PATH)),
	);

	const routes = [
		"/",
		"/pricing",
		"/services",
		...services.map((service) => `/services/${service.id}`),
		"/playground",
		"/changelog",
		...flatten(nav).map((link) => link.route),
	];

	const urls = [...new Set(routes)].map(
		(route) =>
			`  <url><loc>${escapeXml(new URL(route, site).href)}</loc></url>`,
	);
	const xml = [
		'<?xml version="1.0" encoding="UTF-8"?>',
		'<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">',
		...urls,
		"</urlset>",
		"",
	].join("\n");

	return new Response(xml, {
		headers: { "Content-Type": "application/xml; charset=utf-8" },
	});
};
