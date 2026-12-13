import { assertEquals, assertStringIncludes } from "@std/assert";
import { copyTarget } from "../../src/components/docs/code-name.ts";
import { glyphCssFor } from "../../src/components/docs/docs-glyphs.ts";
import {
	breakAtSeparators,
	diagramText,
	enhanceDocsHtml,
	keepCompoundsInText,
	keepLastWordsTogether,
	keepProseWhole,
	LONG_KEY,
	setsMonoSymbols,
	splitAfterLede,
	tightenParens,
} from "../../src/components/docs/enhance-html.ts";

Deno.test("short inline code stays whole, long inline code still wraps", () => {
	const html = enhanceDocsHtml(
		"<p>Press <code>Mod-Alt-6</code> or <code>[ ]</code>, then call <code>createEngine([bold(), italic(), heading()])</code>.</p>",
	);
	assertStringIncludes(html, '<code class="docs-nw">Mod-Alt-6</code>');
	assertStringIncludes(html, '<code class="docs-nw">[ ]</code>');
	assertStringIncludes(
		html,
		"<code>createEngine([bold(), italic(), heading()])</code>",
	);
});

Deno.test("entities count as one character each", () => {
	const html = enhanceDocsHtml("<p><code>&lt;canvist-editor&gt;</code></p>");
	assertStringIncludes(
		html,
		'<code class="docs-nw">&lt;canvist-editor&gt;</code>',
	);
});

Deno.test("code blocks are left alone", () => {
	const pre =
		'<pre class="astro-code" data-language="ts"><code><span>x</span></code></pre>';
	const html = enhanceDocsHtml(pre);
	assertEquals(html.includes("docs-nw"), false);
});

Deno.test("footnote digits become <sup> with the face's own digits", () => {
	const html = enhanceDocsHtml(
		"<p>1,000 key events on the web ⁴ and 326.8 KB ³.</p>",
	);
	assertStringIncludes(html, "web<sup>4</sup> and");
	assertStringIncludes(html, "KB<sup>3</sup>.");
});

Deno.test("arrows and comparisons are drawn, and never end a line", () => {
	const html = enhanceDocsHtml(
		"<p>≥ 99% / ≤ 2 frames, &lt; 100 µs, &#x3C; 5 µs, a → b</p>",
	);
	assertStringIncludes(
		html,
		'<span class="docs-glyph docs-glyph--ge">≥</span> 99%',
	);
	assertStringIncludes(html, "&lt; 100 µs");
	assertStringIncludes(html, "&#x3C; 5 µs");
	assertStringIncludes(
		html,
		'a <span class="docs-glyph docs-glyph--rarr">→</span> b',
	);
});

Deno.test("code blocks keep their symbols; inline code only has them drawn", () => {
	const html = enhanceDocsHtml(
		'<p><code>a -> b → c</code></p><pre class="astro-code" data-language="ts"><code>x ≥ 1 ⁴</code></pre>',
	);
	assertStringIncludes(
		html,
		`a -> b <span class="docs-glyph docs-glyph--rarr">→</span> c</code>`,
	);
	assertStringIncludes(html, "x ≥ 1 ⁴</code></pre>");
});

Deno.test("a column of measurements is right-aligned, header included", () => {
	const html = enhanceDocsHtml(
		"<table><thead><tr><th>Metric</th><th>Budget</th><th>Note</th></tr></thead><tbody>" +
			"<tr><td>Keystroke</td><td>&#x3C; 2 µs</td><td>fast</td></tr>" +
			"<tr><td>Paint</td><td>≥ 99% / ≥ 85%</td><td>cached</td></tr>" +
			"</tbody></table>",
	);
	assertStringIncludes(html, '<th class="docs-num">Budget</th>');
	assertStringIncludes(html, "<th>Note</th>");
	assertStringIncludes(html, "<td>Keystroke</td>");
	assertEquals((html.match(/<td class="docs-num docs-fig">/g) ?? []).length, 2);
});

Deno.test("footnote markers link to their notes, and say 'note' to screen readers", () => {
	const html = enhanceDocsHtml(
		"<table><tbody><tr><td>p95 ⁴</td><td>0.25 px¹</td></tr></tbody></table>" +
			"<p>¹ WebKit rounds. ² Firefox ends late.</p><p>⁴ Chromium on a Mac.</p>",
	);
	assertStringIncludes(
		html,
		'p95<sup id="ref-4"><a class="docs-note-ref" href="#note-4"><span class="visually-hidden"> note </span>4</a></sup>',
	);
	// The marker stays on its word's line.
	assertStringIncludes(html, '<span class="docs-nobr">p95<sup id="ref-4">');
	assertStringIncludes(html, '<span class="docs-nobr">px<sup id="ref-1">');
	// A referenced note links back to its marker; one never referenced has nowhere to go.
	assertStringIncludes(
		html,
		'<sup class="docs-note-num" id="note-1"><a class="docs-note-back" href="#ref-1">',
	);
	assertStringIncludes(
		html,
		'<span class="visually-hidden">, back to reference</span>',
	);
	assertStringIncludes(
		html,
		'<sup class="docs-note-num" id="note-2"><span class="visually-hidden">Note </span>2</sup>',
	);
	assertStringIncludes(html, 'href="#note-1"');
	assertStringIncludes(html, 'id="note-1"');
	assertStringIncludes(html, 'id="note-2"');
	assertStringIncludes(html, 'id="note-4"');
	assertEquals(html.match(/id="note-4"/g)?.length, 1);
});

Deno.test("a 'Custom' or dash cell doesn't stop a column of numbers aligning", () => {
	const html = enhanceDocsHtml(
		"<table><thead><tr><th>Plan</th><th>Included MADs</th></tr></thead><tbody>" +
			"<tr><td>Hobby</td><td>1,000</td></tr><tr><td>Builder</td><td>10,000</td></tr>" +
			"<tr><td>Scale</td><td>150,000</td></tr><tr><td>Enterprise</td><td>Custom</td></tr></tbody></table>",
	);
	assertStringIncludes(html, "docs-num");
});

Deno.test("long inline code may break after a slash or underscore, never before trailing punctuation", () => {
	const html = enhanceDocsHtml(
		"<p>See <code>packages/canvist_core/src/long_module_name.rs</code>.</p>",
	);
	assertStringIncludes(
		html,
		"<code>packages/<wbr>canvist_<wbr>core/<wbr>src/<wbr>long_<wbr>module_<wbr>name.rs</code>.",
	);
	// Markup inside the code is left as it is; a trailing separator gets no break.
	assertEquals(
		breakAtSeparators('<span class="a_b">x/y</span>/'),
		'<span class="a_b">x/<wbr>y</span>/',
	);
});

Deno.test("a hyphenated word in a heading, a link or body text never breaks at its hyphen", () => {
	const html = enhanceDocsHtml(
		'<h1>Quick start: Server-side rendering</h1><h2 id="again">Server-side <code>x-y</code></h2><h4 id="deep">Four-level</h4><p>Read <a href="/p">TipTap-compatible notes</a>, not well-known prose.</p><pre><code>a-b</code></pre>',
	);
	assertStringIncludes(
		html,
		'<span class="docs-nw">Server-side</span> rendering</h1>',
	);
	assertStringIncludes(html, '<span class="docs-nw">Server-side</span> <code');
	// Code is already whole, and stays exactly as written.
	assertStringIncludes(html, ">x-y</code>");
	// Lower headings and body text keep short compounds whole too.
	assertStringIncludes(html, '<span class="docs-nw">Four-level</span>');
	assertStringIncludes(
		html,
		'<a class="docs-link-nw" href="/p"><span class="docs-nw">TipTap-compatible</span> notes</a>',
	);
	assertStringIncludes(
		html,
		'not <span class="docs-nw">well-known</span> prose',
	);
	assertStringIncludes(html, "<pre><code>a-b</code></pre>");
});

Deno.test("the book's title is the header's lockup, not two image requests", () => {
	const html = enhanceDocsHtml(
		'<h1 class="brand-title"><img class="brand-light" src="a.svg" alt="canvist"><img class="brand-dark" src="b.svg" alt="canvist"></h1>',
	);
	assertStringIncludes(html, '<use href="#canvist-lockup"></use>');
	assertStringIncludes(
		html,
		'<span class="visually-hidden">canvist documentation</span>',
	);
	assertEquals(html.includes("<img"), false);
});

Deno.test("a table whose first column holds long keys is marked for phones", () => {
	const long = "x".repeat(LONG_KEY);
	const marked = enhanceDocsHtml(
		`<table><tbody><tr><td><code>${long}</code></td><td>A</td></tr></tbody></table>`,
	);
	assertStringIncludes(marked, 'class="docs-table docs-table--long-key"');
	const plain = enhanceDocsHtml(
		"<table><tbody><tr><td>Short</td><td>A</td></tr></tbody></table>",
	);
	assertEquals(plain.includes("docs-table--long-key"), false);
});

Deno.test("a page preloads the mono symbols only when its code sets one", () => {
	assertEquals(
		setsMonoSymbols("<td><code>(c)</code></td><td><code>©</code></td>"),
		true,
	);
	assertEquals(setsMonoSymbols('<code class="x">x<span>²</span></code>'), true);
	assertEquals(setsMonoSymbols("<p>© 2026 canvist</p><code>(c)</code>"), false);
});

Deno.test("≠ and ℠ are drawn, as the fonts lack them", () => {
	const html = enhanceDocsHtml("<p><code>≠</code>, <code>℠</code></p>");
	assertStringIncludes(
		html,
		'<span class="docs-glyph docs-glyph--ne">≠</span>',
	);
	assertStringIncludes(
		html,
		'<span class="docs-glyph docs-glyph--sm">℠</span>',
	);
});

Deno.test("‹ in code and › ↑ ↓ in a code block preload the mono symbols", () => {
	assertEquals(setsMonoSymbols("<p><code>‹</code></p>"), true);
	assertEquals(setsMonoSymbols("<p><code>a › b</code></p>"), false);
	assertEquals(
		setsMonoSymbols(
			'<pre class="astro-code"><code><span>↑ up</span></code></pre>',
		),
		true,
	);
});

Deno.test("a code block draws the symbols Geist Mono lacks one cell wide", () => {
	const html = enhanceDocsHtml(
		'<pre class="astro-code"><code><span>// ⌘⇧Z</span>\n<span>a → b</span></code></pre>',
	);
	for (const name of ["cmd", "shift", "rarr"]) {
		assertStringIncludes(
			html,
			`<span class="docs-glyph docs-glyph--cell docs-glyph--${name}">`,
		);
	}
	// The characters stay, so Copy gives exactly what was written.
	assertStringIncludes(html, "⌘</span>");
	assertEquals(html.includes("docs-glyph--larr"), false);
});

Deno.test("the On this page list keeps hyphenated words whole and escapes text", () => {
	assertEquals(
		keepCompoundsInText("TipTap-compatible JSON <b>"),
		'<span class="docs-nw">TipTap-compatible</span> JSON &lt;b&gt;',
	);
});

Deno.test("a code block's Copy button names what it copies", () => {
	assertEquals(copyTarget("TypeScript"), "TypeScript code");
	assertEquals(copyTarget("Diagram"), "diagram");
	assertEquals(copyTarget(" "), "code");
});

Deno.test("a heading's # link sits beside it, so its name is the title once", () => {
	const html = enhanceDocsHtml(
		'<h2 id="one-core">One <code>core</code></h2><p>Text.</p>',
	);
	assertStringIncludes(
		html,
		'<div class="docs-h docs-h--2"><h2 id="one-core">One <code class="docs-nw">core</code></h2><a class="docs-anchor" href="#one-core" aria-label="Link to section: One core"></a></div>',
	);
	assertEquals(
		/<h2[^>]*>[^]*?<a class="docs-anchor"[^]*?<\/h2>/.test(html),
		false,
	);
});

Deno.test("a box diagram is an image named by its bands, and keeps its text", () => {
	const pre =
		'<pre class="astro-code" tabindex="0" data-language="text"><code>' +
		[
			"┌──────────┐",
			"│ Your app: toolbar │",
			"├──────────┤",
			"│ Host     │",
			"│ input, IME │",
			"├──────────┤",
			"│ core (Rust) │",
			"│ model · layout │",
			"└──────────┘",
		].map((line) => `<span class="line"><span>${line}</span></span>`).join(
			"\n",
		) +
		"</code></pre>";
	assertEquals(
		diagramText(pre),
		"Diagram, top to bottom. Your app: toolbar. Host: input, IME. core (Rust): model, layout.",
	);
	const html = enhanceDocsHtml(pre);
	assertStringIncludes(
		html,
		'<pre role="img" aria-label="Diagram, top to bottom. Your app: toolbar. Host: input, IME. core (Rust): model, layout." class="astro-code"',
	);
	assertStringIncludes(html, "│ Host     │");
});

Deno.test("a paragraph's short last word shares a line with the word before it", () => {
	assertEquals(
		keepLastWordsTogether(
			"<p>The editor paints every pixel itself, so it is a real editor.</p>",
		),
		"<p>The editor paints every pixel itself, so it is a real\u00a0editor.</p>",
	);
	// Short paragraphs, long last words, and words in code or links are left alone.
	assertEquals(
		keepLastWordsTogether("<p>Run the server.</p>"),
		"<p>Run the server.</p>",
	);
	const long =
		"<p>One two three four five six seven eight nine extraordinarily.</p>";
	assertEquals(keepLastWordsTogether(long), long);
	const linked =
		'<p>One two three four five six seven eight nine <a href="#x">see this</a></p>';
	assertEquals(keepLastWordsTogether(linked), linked);
	const coded =
		"<p>One two three four five six seven eight nine <code>a b</code></p>";
	assertEquals(keepLastWordsTogether(coded), coded);
	const pre =
		"<pre><code><p>one two three four five six seven eight nine ten</p></code></pre>";
	assertEquals(keepLastWordsTogether(pre), pre);
});

Deno.test("parentheses hug the inline code they wrap", () => {
	assertEquals(
		tightenParens(
			'<p>its CRDT (<code>canvist_crdt</code>) and (<a href="#x"><code>y</code></a>)</p>',
		),
		'<p>its CRDT <span class="docs-paren-open">(</span><code>canvist_crdt</code><span class="docs-paren-close">)</span> and <span class="docs-paren-open">(</span><a href="#x"><code>y</code></a><span class="docs-paren-close">)</span></p>',
	);
	const pre = "<pre><code>f(<code>x</code>)</code></pre>";
	assertEquals(tightenParens(pre), pre);
	// A heading's `#` follows its last word with no space a line could break at.
	assertStringIncludes(
		enhanceDocsHtml('<h2 id="a">Run a sync server</h2>'),
		'server</h2><a class="docs-anchor"',
	);
});

Deno.test("body text keeps short hyphenated words and short links whole", () => {
	const html = keepProseWhole(
		'<p>Use find-in-page on a single-document app, not a-very-long-hyphenated-compound-word. See <a href="/docs/cloud/sync">canvist Cloud Sync</a> or <a href="/docs">the whole guide to every page</a>.</p>',
	);
	assertEquals(
		html.includes('<span class="docs-nw">find-in-page</span>'),
		true,
	);
	assertEquals(
		html.includes('<span class="docs-nw">single-document</span>'),
		true,
	);
	// Longer than 18 characters: free to break.
	assertEquals(
		html.includes('docs-nw">a-very-long-hyphenated-compound-word'),
		false,
	);
	assertEquals(
		html.includes('<a class="docs-link-nw" href="/docs/cloud/sync">'),
		true,
	);
	assertEquals(html.includes('<a href="/docs">the whole guide'), true);
});

Deno.test("prose rules leave code, classed links and kept words alone", () => {
	const html = keepProseWhole(
		'<p><code>a-b</code> <a class="docs-anchor" href="#x">x</a> <span class="docs-nw">read-only</span></p><pre><code>no-wrap here</code></pre>',
	);
	assertEquals(
		html,
		'<p><code>a-b</code> <a class="docs-anchor" href="#x">x</a> <span class="docs-nw">read-only</span></p><pre><code>no-wrap here</code></pre>',
	);
});

Deno.test("the folded contents on a phone go after the title and the lede, not above them", () => {
	const page =
		`<h1 id="t">Title</h1>\n<p class="lede">Lede.</p>\n<h2 id="a">A</h2><p>Body.</p>`;
	assertEquals(splitAfterLede(page), [
		`<h1 id="t">Title</h1>\n<p class="lede">Lede.</p>`,
		`\n<h2 id="a">A</h2><p>Body.</p>`,
	]);
	// A page that opens straight into a section keeps the contents under the title.
	assertEquals(splitAfterLede(`<h1>T</h1><h2>A</h2>`), [
		`<h1>T</h1>`,
		`<h2>A</h2>`,
	]);
	// Without a title, the contents lead.
	assertEquals(splitAfterLede(`<p>x</p>`), ["", `<p>x</p>`]);
});

Deno.test("comma-qualified code fence languages like rust,ignore display as their base language", () => {
	const html = enhanceDocsHtml(
		'<pre class="astro-code" data-language="rust,ignore"><code>fn main() {}</code></pre>',
	);
	assertStringIncludes(
		html,
		'<span class="docs-code__lang" aria-hidden="true">Rust</span>',
	);
	assertStringIncludes(html, 'class="docs-copy"');
	assertStringIncludes(html, '<span class="visually-hidden"> Rust code</span>');
});

Deno.test("live code blocks emit build-time Run buttons alongside Copy", () => {
	const html = enhanceDocsHtml(
		'<pre class="astro-code" data-language="ts" data-live="server"><code>console.log(1);</code></pre>',
	);
	assertStringIncludes(html, 'class="docs-copy"');
	assertStringIncludes(html, 'class="docs-run"');
});

Deno.test("glyphCssFor emits only the glyph masks present in the page HTML", () => {
	assertEquals(glyphCssFor("<p>Plain prose</p>"), "");
	const css = glyphCssFor(
		'<p><span class="docs-glyph docs-glyph--rarr">→</span></p>',
	);
	assertStringIncludes(css, ".docs-glyph{");
	assertStringIncludes(css, ".docs-glyph--rarr{");
	assertEquals(css.includes(".docs-glyph--larr"), false);
	assertEquals(css.includes(".docs-glyph--cell"), false);
});
