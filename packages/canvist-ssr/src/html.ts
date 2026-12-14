/**
 * HTML-only server-side rendering for canvist documents: semantic HTML and a
 * stylesheet laid out exactly as `@canvist/web` paints the document, without
 * bundling `parley` or the fallback font required only for SVG output.
 *
 * ```ts
 * import { createHtmlRenderer } from "@canvist/ssr/html";
 *
 * const renderer = await createHtmlRenderer({ theme: { scheme: "dark" } });
 * const { html, css } = renderer.html(
 * 	{ format: "markdown", input: "# Release notes" },
 * 	{ width: 640 },
 * );
 * ```
 *
 * @module
 */
import {
	bundled,
	type Content,
	type Extensions,
	loadOnce,
	type StarterKit,
	type ThemeOptions,
	type WasmSource,
} from "@canvist/core";
import { starterKit } from "@canvist/core/extensions";
import init, { WasmRenderer } from "../wasm-html/canvist_ssr_html.js";

export {
	type CanvistError,
	type Content,
	isCanvistError,
	type StarterKit,
	type ThemeOptions,
	type WasmSource,
} from "@canvist/core";

const BUNDLED = new URL(
	"../wasm-html/canvist_ssr_html_bg.wasm",
	import.meta.url,
);

const loading = loadOnce<WasmSource>(async (source) => {
	await init({ module_or_path: source ?? await bundled(BUNDLED) });
});

/**
 * Load the HTML-only rendering WebAssembly module once. Later calls share the
 * first call's promise, or try again if it failed.
 */
export function loadHtmlRenderer(source?: WasmSource): Promise<void> {
	return loading(source);
}

/** Options for {@link createHtmlRenderer}. */
export interface HtmlRendererOptions<E extends Extensions> {
	/** The extensions documents use, TipTap's StarterKit by default. Pass the editor's. */
	readonly extensions?: E;
	/** The theme. Pass the browser editor's `theme`, or the HTML won't line up with it. */
	readonly theme?: ThemeOptions;
	/** Where the rendering module comes from; see {@link loadHtmlRenderer}. */
	readonly wasm?: WasmSource;
}

/** How wide to render. */
export interface RenderOptions {
	/**
	 * The content width in CSS pixels. It must equal the width of the
	 * element the browser editor hydrates in.
	 */
	readonly width: number;
}

/** Server-rendered HTML and the stylesheet it needs. */
export interface RenderedHtml {
	/** A `<div class="cv-doc">` fragment. Put it inside the element `createEditor` hydrates. */
	readonly html: string;
	/** The stylesheet, scoped under `.cv-doc`. */
	readonly css: string;
}

/** Load the HTML-only rendering module and create a renderer. */
export async function createHtmlRenderer<
	const E extends Extensions = StarterKit,
>(options: HtmlRendererOptions<E> = {}): Promise<HtmlRenderer<E>> {
	await loadHtmlRenderer(options.wasm);

	return new HtmlRenderer<E>(
		(options.extensions ?? starterKit) as E,
		options.theme ?? {},
	);
}

/**
 * Renders documents to semantic HTML and CSS without bundling SVG text
 * shaping. Create one with {@link createHtmlRenderer}.
 */
export class HtmlRenderer<E extends Extensions = StarterKit> {
	readonly #wasm: WasmRenderer;

	/** @internal Use {@link createHtmlRenderer}, which loads the module first. */
	constructor(extensions: E, theme: ThemeOptions) {
		this.#wasm = new WasmRenderer(
			extensions.map((extension) => extension.name),
			JSON.stringify(theme),
		);
	}

	/** `content` as semantic HTML and its stylesheet. */
	html(content: Content<E>, options: RenderOptions): RenderedHtml {
		const [html = "", css = ""] = this.#wasm.html(
			...encoded(content),
			options.width,
		);

		return { html, css };
	}

	/** `content` as a complete HTML page with no body margin, ready to serve. */
	page(content: Content<E>, options: RenderOptions): string {
		const { html, css } = this.html(content, options);

		return `<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width"><style>${css}</style></head><body style="margin:0">${html}</body></html>`;
	}

	/** Release the renderer's memory now rather than when it is collected. */
	[Symbol.dispose](): void {
		this.#wasm.free();
	}
}

/** `content` as the `[format, input]` pair the module reads. */
function encoded<E extends Extensions>(
	content: Content<E>,
): [format: string, input: string] {
	return "format" in content
		? [content.format, content.input]
		: ["json", JSON.stringify(content)];
}
