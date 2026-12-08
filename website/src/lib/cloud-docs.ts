import { existsSync } from "node:fs";
import type { ServiceId } from "../data/services.ts";
import { repoPath } from "./paths.ts";
import { docsRoute } from "./rehype-docs-links.ts";

export interface CloudDocsLink {
	href: string;
	/** False until canvist Cloud's docs land in `docs/src/cloud/`. */
	published: boolean;
}

/**
 * The docs page for a hosted service. A service with its own page links to
 * it; one without (History, which is next) links to the Cloud overview, and
 * `published: false` tells the page to say the docs are still coming.
 */
export function cloudDocsFor(service: ServiceId): CloudDocsLink {
	const page = `cloud/${service}.md`;
	if (existsSync(repoPath("docs/src", page))) {
		return { href: docsRoute(page), published: true };
	}
	// No page of its own yet: the overview says where the service stands.
	const overview = "cloud/readme.md";
	return existsSync(repoPath("docs/src", overview))
		? { href: docsRoute(overview), published: false }
		: { href: "/docs/quick-start", published: false };
}
