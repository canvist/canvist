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
