import { assertEquals, assertStringIncludes } from "@std/assert";
import { enhanceDocsHtml } from "../../src/components/docs/enhance-html.ts";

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
		'p95<sup><a class="docs-note-ref" href="#note-4"><span class="visually-hidden"> note </span>4</a></sup>',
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
