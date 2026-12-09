import { assertEquals } from "@std/assert";
import type { Element, Root, RootContent, Text } from "hast";
import { fileURLToPath } from "node:url";
import {
	darkTwin,
	imageSize,
	rehypeDocsLinks,
} from "../../src/lib/rehype-docs-links.ts";

const REPO_ROOT = fileURLToPath(new URL("../../../", import.meta.url));

// Raw HTML blocks are not in hast's own union, so they are built as content.
const raw = (value: string) =>
	({ type: "raw", value }) as unknown as RootContent;
const text = (value: string): Text => ({ type: "text", value });
const heading: RootContent = {
	type: "element",
	tagName: "h1",
	properties: {},
	children: [text("canvist_model")],
};

// The rendered nodes, without the blank text between blocks.
function render(path: string, children: RootContent[]): RootContent[] {
	const tree: Root = { type: "root", children };
	rehypeDocsLinks()(tree, { path: `${REPO_ROOT}${path}` });
	return tree.children.filter((node) =>
		node.type !== "text" || node.value.trim() !== ""
	);
}

Deno.test("a readme's centred header (logo, links, badges) is dropped on the site", () => {
	const children = render("crates/canvist_model/readme.md", [
		raw(
			`<p align="center">\n  <a href="https://github.com/canvist/canvist"><picture></picture></a>\n</p>`,
		),
		text("\n"),
		raw(
			`<p align="center">\n  <a href="https://docs.rs"><strong>API</strong></a>\n</p>`,
		),
		text("\n"),
		raw(
			`<p align="center">\n  <a href="https://crates.io"><img src="badge.svg" alt="" /></a>\n</p>`,
		),
		text("\n"),
		heading,
	]);

	assertEquals(children, [heading]);
});

Deno.test("centred blocks after a readme's first heading stay", () => {
	const figure = raw(
		`<p align="center"><img src="https://example.com/shot.png" alt="" /></p>`,
	);
	const children = render("crates/canvist_model/readme.md", [heading, figure]);

	assertEquals(children, [heading, figure]);
});

Deno.test("book pages keep a leading centred block", () => {
	const figure = raw(
		`<p align="center"><img src="https://example.com/shot.png" alt="" /></p>`,
	);
	const children = render("docs/src/guides/performance.md", [figure, heading]);

	assertEquals(children, [figure, heading]);
});

Deno.test("a book image is sized from its file; the first one loads first, later ones lazily", () => {
	const image = (src: string): RootContent => ({
		type: "element",
		tagName: "p",
		properties: {},
		children: [{
			type: "element",
			tagName: "img",
			properties: { src, alt: "" },
			children: [],
		}],
	});
	const [first, second] = render("docs/src/readme.md", [
		image("images/editor-panel.webp"),
		image("images/editor-panel.webp"),
	]) as Element[];
	// The shot has a dark twin, so the image sits in a <picture> after its source.
	const picture = (node: Element | undefined) =>
		node?.children[0] as Element | undefined;
	const props = (node: Element | undefined) =>
		(picture(node)?.children[1] as Element | undefined)?.properties;
	assertEquals(picture(first)?.tagName, "picture");
	assertEquals(
		(picture(first)?.children[0] as Element | undefined)?.properties,
		{
			media: "(prefers-color-scheme: dark)",
			srcSet: "/docs/images/editor-panel-dark.webp",
			dataScheme: "dark",
		},
	);
	assertEquals(props(first)?.["src"], "/docs/images/editor-panel.webp");
	assertEquals(props(first)?.["width"], 1312);
	assertEquals(props(first)?.["height"], 665);
	assertEquals(props(first)?.["fetchpriority"], "high");
	assertEquals(props(first)?.["decoding"], "async");
	assertEquals(props(second)?.["loading"], "lazy");
	assertEquals(props(second)?.["fetchpriority"], undefined);
	assertEquals(imageSize(`${REPO_ROOT}docs/src/images/editor-panel.webp`), {
		width: 1312,
		height: 665,
	});
	assertEquals(
		darkTwin(`${REPO_ROOT}docs/src/images/editor-panel.webp`),
		`${REPO_ROOT}docs/src/images/editor-panel-dark.webp`,
	);
	assertEquals(
		darkTwin(`${REPO_ROOT}docs/src/images/editor-panel-dark.webp`),
		undefined,
	);
});
