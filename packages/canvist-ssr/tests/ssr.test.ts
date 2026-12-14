/**
 * Server-side rendering from TypeScript: HTML, CSS, pages, and SVG.
 *
 * @module
 */
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";

import { createEngine } from "@canvist/headless";
import { createHtmlRenderer } from "../src/html.ts";
import { createRenderer, isCanvistError } from "../src/mod.ts";

/** The Inter file `examples/web` serves and renders with. */
const INTER = new URL(
	"../../../examples/web/public/fonts/inter-variable.ttf",
	import.meta.url,
);

const NOTES = {
	format: "markdown",
	input: "# Release notes\n\n- Faster **typing**",
} as const;

const PAGE_WIDTH = 640;
const NARROW_WIDTH = 480;
const COMPACT_WIDTH = 320;
const LARGE_FONT_SIZE = 18;

test("renders HTML and a stylesheet scoped to .cv-doc", async () => {
	using renderer = await createRenderer();
	const { html, css } = renderer.html(NOTES, { width: PAGE_WIDTH });

	assert.match(html, /^<div class="cv-doc"/);
	assert.match(html, /<h1[^>]*>Release notes<\/h1>/);
	assert.match(html, /<strong[^>]*>typing<\/strong>/);
	assert.match(css, /\.cv-doc/);
});

test("ProseMirror JSON renders like the text it came from", async () => {
	const renderer = await createRenderer();
	const engine = await createEngine();
	using doc = engine.parse(NOTES.format, NOTES.input);

	assert.deepEqual(
		renderer.html(doc.toJson(), { width: NARROW_WIDTH }),
		renderer.html(NOTES, { width: NARROW_WIDTH }),
	);
});

test("the theme reaches the stylesheet", async () => {
	const light = await createRenderer();
	const dark = await createRenderer({
		theme: {
			scheme: "dark",
			bodyFamily: "Inter, sans-serif",
			size: LARGE_FONT_SIZE,
		},
	});
	const lightCss = light.html(NOTES, { width: PAGE_WIDTH }).css;
	const darkCss = dark.html(NOTES, { width: PAGE_WIDTH }).css;

	assert.notEqual(darkCss, lightCss);
	assert.match(darkCss, /Inter, sans-serif/);
	assert.match(darkCss, /18px/);
});

test("page wraps the fragment and stylesheet in a document", async () => {
	const renderer = await createRenderer();
	const page = renderer.page(NOTES, { width: PAGE_WIDTH });
	const { html, css } = renderer.html(NOTES, { width: PAGE_WIDTH });

	assert.match(page, /^<!doctype html>/);
	assert.ok(page.includes(`<style>${css}</style>`));
	assert.ok(page.includes(`<body style="margin:0">${html}</body>`));
});

test("SVG text is measured with registered fonts", async () => {
	const renderer = await createRenderer({
		theme: { bodyFamily: "Inter, sans-serif" },
	});
	const bundled = renderer.svg(NOTES, { width: PAGE_WIDTH });
	const families = renderer.registerFont(await readFile(INTER));
	const inter = renderer.svg(NOTES, { width: PAGE_WIDTH });

	assert.deepEqual(families, ["Inter"]);
	assert.match(bundled, /^<svg/);
	assert.match(inter, /^<svg/);
	assert.notEqual(inter, bundled, "Inter measures differently");
});

test("fonts can be registered when the renderer is created", async () => {
	const font = await readFile(INTER);
	const created = await createRenderer({
		theme: { bodyFamily: "Inter, sans-serif" },
		fonts: [font],
	});
	const registered = await createRenderer({
		theme: { bodyFamily: "Inter, sans-serif" },
	});
	registered.registerFont(font.buffer.slice(
		font.byteOffset,
		font.byteOffset + font.byteLength,
	));

	assert.equal(
		created.svg(NOTES, { width: COMPACT_WIDTH }),
		registered.svg(NOTES, { width: COMPACT_WIDTH }),
	);
});

test("bad themes and widths are CanvistErrors", async () => {
	const renderer = await createRenderer();
	const invalidArgs = (error: unknown) =>
		isCanvistError(error) && error.code === "invalidArgs";

	await assert.rejects(
		createRenderer({ theme: { size: -1 } }),
		invalidArgs,
	);
	assert.throws(() => renderer.html(NOTES, { width: 0 }), invalidArgs);
	assert.throws(() => renderer.svg(NOTES, { width: Number.NaN }), invalidArgs);
	assert.throws(
		() => renderer.html({ format: "json", input: "{" }, { width: PAGE_WIDTH }),
		isCanvistError,
	);
});

test("HTML-only renderer matches the full renderer without SVG fonts", async () => {
	using full = await createRenderer();
	using htmlOnly = await createHtmlRenderer();
	const engine = await createEngine();
	using doc = engine.parse(NOTES.format, NOTES.input);

	assert.deepEqual(
		htmlOnly.html(NOTES, { width: PAGE_WIDTH }),
		full.html(NOTES, { width: PAGE_WIDTH }),
	);
	assert.deepEqual(
		htmlOnly.html(doc.toJson(), { width: NARROW_WIDTH }),
		full.html(NOTES, { width: NARROW_WIDTH }),
	);
	assert.equal(
		htmlOnly.page(NOTES, { width: PAGE_WIDTH }),
		full.page(NOTES, { width: PAGE_WIDTH }),
	);

	using themed = await createHtmlRenderer({
		theme: {
			scheme: "dark",
			bodyFamily: "Inter, sans-serif",
			size: LARGE_FONT_SIZE,
		},
	});
	assert.match(
		themed.html(NOTES, { width: PAGE_WIDTH }).css,
		/Inter, sans-serif/,
	);
	assert.throws(
		() => htmlOnly.html(NOTES, { width: 0 }),
		(error: unknown) => isCanvistError(error) && error.code === "invalidArgs",
	);
});
