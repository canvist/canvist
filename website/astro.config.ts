import { unified } from "@astrojs/markdown-remark";
import { defineConfig } from "astro/config";
import process from "node:process";
import { fileURLToPath } from "node:url";
import { canvistDark, canvistLight } from "./src/lib/code-theme.ts";
import { liveSamples } from "./src/lib/live-samples.ts";
import { rehypeDocsLinks } from "./src/lib/rehype-docs-links.ts";

const repoRoot = fileURLToPath(new URL("..", import.meta.url));

/**
 * The public origin, used for canonical URLs and Open Graph images. LeptosKit
 * Cloud passes `LEPTOSKIT_PUBLIC_ORIGIN` (an `https://…` origin); `SITE_URL`
 * overrides it.
 */
function siteUrl(): string {
	const explicit = process.env["SITE_URL"];
	if (explicit) return explicit;
	const origin = process.env["LEPTOSKIT_PUBLIC_ORIGIN"];
	if (origin) return origin;
	// A build without either (local, CI) still points canonical URLs, Open
	// Graph images and llms.txt at the real site rather than a dev server.
	return "https://canvist.dev";
}

export default defineConfig({
	site: siteUrl(),
	output: "static",
	trailingSlash: "never",
	build: {
		format: "file",
		inlineStylesheets: "always",
	},
	prefetch: {
		prefetchAll: false,
		defaultStrategy: "hover",
	},
	markdown: {
		shikiConfig: {
			// Paint at a few strengths, not a borrowed palette (src/lib/code-theme.ts).
			themes: { light: canvistLight, dark: canvistDark },
			defaultColor: false,
			wrap: false,
			langAlias: {
				"rust,ignore": "rust",
				"rust,no_run": "rust",
				"rust,should_panic": "rust",
				"rust,compile_fail": "rust",
			},
			transformers: [liveSamples],
		},
		processor: unified({ rehypePlugins: [rehypeDocsLinks] }),
	},
	vite: {
		define: {
			// Build-time file reads resolve from here; bundling moves import.meta.url.
			"import.meta.env.REPO_ROOT": JSON.stringify(repoRoot),
		},
		server: {
			// The site reads the docs and the brand assets from the rest of the
			// repository, and links the canvist packages from `packages/`.
			fs: { allow: [repoRoot] },
			// The admin dashboard and analytics talk to canvist Cloud on this
			// origin, as the Caddyfile proxies them in production.
			proxy: {
				"/v1": process.env["CANVIST_CLOUD_URL"] ?? "http://localhost:8080",
			},
		},
		// The canvist packages find their WebAssembly next to their own
		// modules, and pre-bundling in development would move the modules
		// away from it.
		optimizeDeps: {
			exclude: [
				"@canvist/web",
				"@canvist/headless",
				"@canvist/collab",
				"@canvist/ssr",
			],
		},
		// The packages are linked from `packages/`, where each links its own
		// `@canvist/core`; the site resolves one copy, so `@canvist/headless`
		// and `@canvist/collab` share their classes.
		resolve: {
			dedupe: ["@canvist/core"],
		},
		build: {
			assetsInlineLimit: 0,
		},
		// The sandbox's server realm is a module worker that loads canvist's
		// packages on demand, which needs code splitting.
		worker: {
			format: "es",
		},
	},
});
