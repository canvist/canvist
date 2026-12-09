import type { Element, ElementContent, Root, RootContent } from "hast";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, normalize, relative } from "node:path";
import { fileURLToPath } from "node:url";

/** The mdBook source the `/docs` section renders. */
export const DOCS_SOURCE = fileURLToPath(
	new URL("../../../docs/src/", import.meta.url),
);
const REPO_ROOT = fileURLToPath(new URL("../../../", import.meta.url));
const REPO_BLOB = "https://github.com/canvist/canvist/blob/main/";

/** Crate and package readmes, which `/docs` renders under "Rust crates" and "Packages". */
const README = /^(crates|packages)\/([^/]+)(?:\/readme\.md)?\/?$/i;

/**
 * Maps a markdown file inside `docs/src` to its route: `guides/performance.md`
 * becomes `/docs/guides/performance`, and a `readme.md` becomes its folder.
 */
export function docsRoute(pathInDocs: string): string {
	const withoutExt = pathInDocs.replace(/\.md$/, "");
	const route = withoutExt.replace(/(^|\/)readme$/, "");
	return route === "" ? "/docs" : `/docs/${route}`;
}

/**
 * The docs path a crate or package readme renders at, such as
 * `crates/canvist_model.md` for `crates/canvist_model/readme.md`. `undefined`
 * for anything that isn't one.
 */
export function readmeDocsPath(pathInRepo: string): string | undefined {
	const match = README.exec(pathInRepo);
	if (!match) return undefined;
	const [, kind = "", name = ""] = match;
	return `${kind}/${name}.md`;
}

/** Whether a source file is one the docs render, and so needs its links rewritten. */
function rendersInDocs(file: string): boolean {
	if (file.startsWith(DOCS_SOURCE)) return true;
	return readmeDocsPath(relative(REPO_ROOT, file)) !== undefined;
}

function rewrite(href: string, sourceFile: string): string {
	if (/^[a-z]+:|^#|^\//i.test(href)) return href;
	const [path = "", hash] = href.split("#", 2);
	const suffix = hash === undefined ? "" : `#${hash}`;
	const target = normalize(join(dirname(sourceFile), path));
	const inDocs = relative(DOCS_SOURCE, target);
	if (!inDocs.startsWith("..") && target.endsWith(".md")) {
		return docsRoute(inDocs) + suffix;
	}
	const inRepo = relative(REPO_ROOT, target);
	const readme = readmeDocsPath(inRepo);
	if (readme !== undefined) return docsRoute(readme) + suffix;
	// Anything else in the repository (sources, workflows) lives on GitHub.
	return REPO_BLOB + inRepo + suffix;
}

/** Images inside the book are served from `/docs/...` by `pages/docs/images/[...file].ts`. */
function rewriteImage(src: string, sourceFile: string): string {
	if (/^[a-z]+:|^\//i.test(src)) return src;
	const target = normalize(join(dirname(sourceFile), src));
	const inDocs = relative(DOCS_SOURCE, target);
	return inDocs.startsWith("..")
		? REPO_BLOB + relative(REPO_ROOT, target) + "?raw=true"
		: `/docs/${inDocs}`;
}

/**
 * The pixel size of a PNG or WebP inside the book, read from its header, so
 * the page can reserve the picture's box before it loads (no layout shift).
 * `undefined` for other formats and for files outside `docs/src`.
 */
export function imageSize(
	file: string,
): { width: number; height: number } | undefined {
	let bytes: Uint8Array;
	try {
		bytes = readFileSync(file);
	} catch {
		return undefined;
	}
	const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
	const ascii = (start: number, length: number) =>
		String.fromCharCode(...bytes.subarray(start, start + length));
	if (bytes.length > 24 && ascii(1, 3) === "PNG") {
		return { width: view.getUint32(16), height: view.getUint32(20) };
	}
	if (bytes.length > 30 && ascii(0, 4) === "RIFF" && ascii(8, 4) === "WEBP") {
		const chunk = ascii(12, 4);
		if (chunk === "VP8 ") {
			return {
				width: view.getUint16(26, true) & 0x3fff,
				height: view.getUint16(28, true) & 0x3fff,
			};
		}
		if (chunk === "VP8L") {
			const bits = view.getUint32(21, true);
			return {
				width: (bits & 0x3fff) + 1,
				height: ((bits >> 14) & 0x3fff) + 1,
			};
		}
		if (chunk === "VP8X") {
			const u24 = (at: number) =>
				bytes[at]! | (bytes[at + 1]! << 8) | (bytes[at + 2]! << 16);
			return { width: u24(24) + 1, height: u24(27) + 1 };
		}
	}
	return undefined;
}

/**
 * Gives a raster picture from the book its size, so its box is reserved
 * before it loads, and decodes it off the main thread. The first picture
 * near the top of a page is usually its largest paint, so it loads at high
 * priority; every other picture waits until it is near the viewport.
 */
function sizeImage(element: Element, file: string, first: boolean): void {
	const size = imageSize(file);
	if (size === undefined) return;
	element.properties["width"] = size.width;
	element.properties["height"] = size.height;
	element.properties["decoding"] = "async";
	if (first) element.properties["fetchpriority"] = "high";
	else element.properties["loading"] = "lazy";
	const twin = darkTwin(file);
	const twinSize = twin === undefined ? undefined : imageSize(twin);
	if (
		twin !== undefined && twinSize?.width === size.width &&
		twinSize.height === size.height
	) {
		darkTwins.set(element, `/docs/${relative(DOCS_SOURCE, twin)}`);
	}
}

/** Pictures whose dark twin was found, and the twin's served path. */
const darkTwins = new WeakMap<Element, string>();

/**
 * The dark twin of a product shot: `name-dark.webp` beside `name.webp`, the
 * same size. `undefined` when there is none (or the picture is a twin).
 */
export function darkTwin(file: string): string | undefined {
	if (/-dark\.[a-z]+$/i.test(file)) return undefined;
	const twin = file.replace(/(\.[a-z]+)$/i, "-dark$1");
	return existsSync(twin) ? twin : undefined;
}

/**
 * A picture with a dark twin becomes a <picture>: the dark shot when the
 * system is dark. DocsLayout points the source at the pinned theme, if any.
 */
function withDarkTwin(img: Element): Element {
	const twin = darkTwins.get(img);
	if (twin === undefined) return img;
	return {
		type: "element",
		tagName: "picture",
		properties: {},
		children: [
			{
				type: "element",
				tagName: "source",
				properties: {
					media: "(prefers-color-scheme: dark)",
					srcSet: twin,
					dataScheme: "dark",
				},
				children: [],
			},
			img,
		],
	};
}

/** Inline HTML in markdown (mdBook pages use it for images) stays a `raw` string node. */
interface RawNode {
	type: "raw";
	value: string;
}

function isRaw(node: unknown): node is RawNode {
	return typeof node === "object" && node !== null &&
		(node as { type?: unknown }).type === "raw";
}

function rewriteRaw(node: RawNode, sourceFile: string): void {
	node.value = node.value
		.replace(
			/(<img\b[^>]*\bsrc=")([^"]+)(")/gi,
			(_, before: string, src: string, after: string) =>
				before + rewriteImage(src, sourceFile) + after,
		)
		.replace(
			/(<a\b[^>]*\bhref=")([^"]+)(")/gi,
			(_, before: string, href: string, after: string) =>
				before + rewrite(href, sourceFile) + after,
		);
}

/** Per-page state while the tree is walked. */
const state = { firstImage: false };

function rewriteElement(element: Element, sourceFile: string): void {
	const attribute = element.tagName === "a"
		? "href"
		: element.tagName === "img"
		? "src"
		: undefined;
	if (attribute === undefined) return;
	const value = element.properties[attribute];
	if (typeof value !== "string") return;
	element.properties[attribute] = attribute === "href"
		? rewrite(value, sourceFile)
		: rewriteImage(value, sourceFile);
	if (attribute === "src" && !/^[a-z]+:|^\//i.test(value)) {
		const target = normalize(join(dirname(sourceFile), value));
		if (target.startsWith(DOCS_SOURCE)) {
			sizeImage(element, target, state.firstImage);
			state.firstImage = false;
		}
	}
}

function visit(
	node: Root | ElementContent | RootContent,
	sourceFile: string,
): void {
	if (!("children" in node)) return;
	for (const [index, child] of node.children.entries()) {
		if (isRaw(child)) rewriteRaw(child, sourceFile);
		else if (child.type === "element") {
			rewriteElement(child, sourceFile);
			const picture = withDarkTwin(child);
			if (picture !== child) {
				node.children[index] = picture;
				continue;
			}
		}
		visit(child, sourceFile);
	}
}

function isBlankText(node: RootContent): boolean {
	return node.type === "text" && "value" in node && node.value.trim() === "";
}

/**
 * Readmes open with a centred header for GitHub, crates.io, npm, and pub.dev:
 * the logo, then links and badges. On the site the page header already
 * carries all of that, so every leading centred block is dropped.
 */
function dropReadmeHeader(tree: Root): void {
	for (;;) {
		const index = tree.children.findIndex((child) => !isBlankText(child));
		// `unknown`: raw nodes are not in hast's own union, so narrowing one is `never`.
		const first: unknown = tree.children[index];
		if (
			!isRaw(first) || !/^<p align="center">[\s\S]*<\/p>\s*$/.test(first.value)
		) return;
		tree.children.splice(0, index + 1);
	}
}

/**
 * Rewrites the relative `.md` links and image paths mdBook and GitHub
 * understand into site routes, so the same markdown works in the book, on
 * GitHub, and here. Applies to `docs/src` and to crate and package readmes.
 */
export function rehypeDocsLinks() {
	return (tree: Root, file: { path?: string }) => {
		if (file.path === undefined || !rendersInDocs(file.path)) return;
		if (!file.path.startsWith(DOCS_SOURCE)) dropReadmeHeader(tree);
		// Only a picture among the page's first few blocks can be its largest paint.
		state.firstImage = true;
		for (const [index, child] of tree.children.entries()) {
			if (index >= 8) state.firstImage = false;
			if (isRaw(child)) rewriteRaw(child, file.path);
			else if (child.type === "element") rewriteElement(child, file.path);
			visit(child, file.path);
		}
		state.firstImage = false;
	};
}
