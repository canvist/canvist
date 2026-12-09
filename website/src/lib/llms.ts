import { readFileSync } from "node:fs";
import { dirname, join, normalize } from "node:path/posix";
import {
	firstHeading,
	firstParagraph,
	readSummary,
	SUMMARY_PATH,
	type SummaryEntry,
} from "./docs-nav.ts";
import { docsRoute } from "./rehype-docs-links.ts";

/**
 * `/llms.txt` and `/llms-full.txt` (https://llmstxt.org): the docs for AI
 * agents, built from `docs/src/SUMMARY.md` so they list exactly the book's
 * pages, in its order.
 *
 * - `llms.txt` is an index: one link per page with its first paragraph,
 *   grouped by the summary's parts.
 * - `llms-full.txt` is every page's markdown in one file, with relative
 *   links made absolute, for agents that read the whole thing at once.
 */

const SUMMARY_LINE =
	"canvist is a rich-text editor you build from extensions. A Rust core paints every pixel to a canvas, the same engine runs in the browser (with React and Vue), in React Native, Flutter, iOS, Android, desktop, and Lynx apps, and on servers (TypeScript, Rust, Dart), documents collaborate (the 0.2.2 packages on the registries sync through Yjs and y-websocket's protocol; canvist's own CRDT, `canvist_crdt`, and the binary `canvist-sync` v1 protocol are on `main`, ship in the next release, and are what canvist Cloud Sync speaks), and typed APIs make calling an unregistered extension a compile error.";

const NOTES = [
	"canvist 0.2.2 is published on npm (`@canvist/*`), crates.io (`canvist`, `canvist_desktop` and the other crates), pub.dev (`canvist`, `canvist_flutter`, `canvist_extensions`), Maven Central (`io.github.ifiokjr:canvist-android`), and Swift Package Manager (`github.com/canvist/canvist-swift`). Install from the registry, as each quick start shows. Two exceptions: `@canvist/extension-markdown-reveal` is not on npm (import `markdownReveal` from `@canvist/headless/full` or `@canvist/web/full`), and the iOS `Canvist` pod is not on CocoaPods. `canvist_crdt` on crates.io is only a placeholder until the next release. Until 1.0, a minor release can change APIs.",
	"Available: `canvist` (Rust), `@canvist/headless` (Node, Deno, Bun, Workers), `@canvist/collab` (the same, as collaborating peers: Yjs in 0.2.2, `canvist-sync` v1 from the next release), `@canvist/ssr` (server-side rendering), `@canvist/scene` (canvas scenes on servers), `@canvist/core` (types and extension descriptors, no WebAssembly), `canvist` (Dart), `canvist_flutter`, `canvist_desktop` (macOS, Windows, and Linux), `@canvist/web`, `@canvist/react`, `@canvist/vue`, `@canvist/canvas`, the `Canvist` Swift package (iOS), and `canvist-android`. In preview: `@canvist/react-native` and `@canvist/lynx`, which are on npm but need the iOS `Canvist` pod built from the repository, because it isn't on CocoaPods. One package per extension is on npm as `@canvist/extension-<name>` (for example `@canvist/extension-table`, 42 of them at 0.2.2); `@canvist/headless/full` and `@canvist/web/full` bundle them all. In Dart every extension is in `canvist_extensions`. Do not invent other packages.",
	"Read the agent guide first: it has the minimal integration per platform, a checklist, and common pitfalls.",
];

/** One page of the book, in summary order. */
export interface LlmsPage {
	path: string;
	title: string;
	part: string | undefined;
	markdown: string;
}

/** The book's pages in summary order, read from `docsRoot` (`docs/src`). */
export function readLlmsPages(docsRoot: string): LlmsPage[] {
	return pagesFrom(
		readSummary(join(docsRoot, SUMMARY_PATH)),
		(path) => readFileSync(join(docsRoot, path), "utf8"),
	);
}

export function pagesFrom(
	summary: Map<string, SummaryEntry>,
	read: (path: string) => string,
): LlmsPage[] {
	return [...summary].map(([path, entry]) => ({
		path,
		title: entry.title,
		part: entry.part,
		markdown: read(path),
	}));
}

function absolute(route: string, site: URL): string {
	return new URL(route, site).href;
}

/** `llms.txt`: the index. */
export function llmsIndex(pages: readonly LlmsPage[], site: URL): string {
	const lines = [
		"# canvist",
		"",
		`> ${SUMMARY_LINE}`,
		"",
		...NOTES.map((note) => `- ${note}`),
	];
	let part: string | undefined;
	for (const page of pages) {
		const heading = page.part ?? "Docs";
		if (heading !== part) {
			lines.push("", `## ${heading}`, "");
			part = heading;
		}
		const summary = firstParagraph(withoutHtml(page.markdown), 200);
		const link = `- [${page.title}](${absolute(docsRoute(page.path), site)})`;
		lines.push(summary === undefined ? link : `${link}: ${summary}`);
	}
	lines.push(
		"",
		"## Optional",
		"",
		`- [Every page in one file](${
			absolute("/llms-full.txt", site)
		}): the full docs as markdown`,
		"- [Source and examples](https://github.com/canvist/canvist): the repository",
		"",
	);
	return lines.join("\n");
}

/** `llms-full.txt`: every page's markdown, with links made absolute. */
export function llmsFull(pages: readonly LlmsPage[], site: URL): string {
	const sections = pages.map((page) => {
		const body = absoluteLinks(withoutHtml(page.markdown), page.path, site)
			.trim();
		const source = absolute(docsRoute(page.path), site);
		const title = firstHeading(body) === undefined ? `# ${page.title}\n\n` : "";
		return `${title}${body}\n\nSource: ${source}`;
	});
	return `# canvist\n\n> ${SUMMARY_LINE}\n\n${sections.join("\n\n---\n\n")}\n`;
}

/** Drops the HTML the book uses for its logo, which means nothing as text. */
function withoutHtml(markdown: string): string {
	return markdown.replace(
		/^<h1 class="brand-title">[\s\S]*?<\/h1>\s*/m,
		"# canvist\n\n",
	);
}

const LINK = /(\]\()([^)\s]+)(\))/g;

/** Rewrites `./other.md#part` links, relative to `path`, to absolute site URLs. */
export function absoluteLinks(
	markdown: string,
	path: string,
	site: URL,
): string {
	return markdown.replace(
		LINK,
		(whole, open: string, href: string, close: string) => {
			if (/^[a-z]+:|^#/i.test(href)) return whole;
			if (href.startsWith("/")) return `${open}${absolute(href, site)}${close}`;
			const [target = "", hash] = href.split("#", 2);
			const resolved = normalize(join(dirname(path), target));
			if (resolved.startsWith("..")) return whole;
			const route = resolved.endsWith(".md")
				? docsRoute(resolved)
				: `/docs/${resolved}`;
			return `${open}${absolute(route, site)}${
				hash === undefined ? "" : `#${hash}`
			}${close}`;
		},
	);
}
