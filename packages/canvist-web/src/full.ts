/**
 * The editor with every extension canvist ships.
 *
 * `createEditor` here makes an editor from a build of canvist with every
 * extension inside, and the layout and theme for their blocks and marks:
 * tables, callouts, math, media, ink, and the rest. It is a third
 * WebAssembly module, so editors with only the StarterKit never download
 * it. Everything `@canvist/web` exports is here too, and every extension
 * beyond the StarterKit; `createEditor` here takes them all, and `load`
 * loads this module.
 *
 * ```ts
 * import { allExtensions, createEditor } from "@canvist/web/full";
 *
 * const editor = await createEditor(document.querySelector("#editor")!, {
 * 	extensions: allExtensions,
 * 	content: { format: "markdown", input: "| a | b |\n| - | - |\n| 1 | 2 |" },
 * });
 * editor.commands.addRowAfter();
 * ```
 *
 * @module
 */
import { type Extensions, loadOnce, type StarterKit } from "@canvist/core";
import init, { WebEditor } from "../wasm-full/canvist_web.js";
import { Editor, type EditorOptions } from "./editor.ts";
import type { WasmSource } from "./load.ts";
import type { Plugins } from "./plugin.ts";

export type {
	CanvistError,
	CommandName,
	CommandParams,
	Commands,
	Content,
	DocJson,
	ErrorCode,
	ExtensionDescriptor,
	Extensions,
	Format,
	Position,
	Queries,
	QueryName,
	QueryParams,
	QueryResult,
	Range,
	Registered,
	StarterKit,
	ThemeOptions,
} from "@canvist/core";
export * from "@canvist/core/extensions";
export * from "@canvist/core/extras";
export {
	borderScale,
	detectBreaks,
	Editor,
	type EditorOptions,
	type EditorStats,
	type FrameReport,
	type Geometry,
	type InputLatency,
	type LineBreaks,
	pixelGrid,
} from "./editor.ts";
export { familyName, FontWatcher } from "./font-watcher.ts";
export { type InputMode, usesEditContext } from "./input.ts";
export type { WasmSource } from "./load.ts";
export { CanvasMeasurer, type MeasureListener } from "./measure.ts";
export { detectPlatform, type KeyPlatform } from "./platform.ts";
export type { Plugin, PluginApis, PluginContext, Plugins } from "./plugin.ts";

const loading = loadOnce<WasmSource>(async (source) => {
	await init({
		module_or_path: source ??
			new URL("../wasm-full/canvist_web_bg.wasm", import.meta.url),
	});
});

/**
 * Load the full WebAssembly module once, or again after a load that
 * failed. Without a source it is fetched from next to this file, which
 * bundlers such as Vite follow.
 */
export function load(source?: WasmSource): Promise<void> {
	return loading(source);
}

/**
 * Create an editor that can use any extension: `@canvist/web`'s
 * `createEditor`, with every extension inside. `options.wasm` is where the
 * full module comes from.
 */
export async function createEditor<
	const E extends Extensions = StarterKit,
	const P extends Plugins = [],
>(
	element: HTMLElement,
	options: EditorOptions<E, P> = {},
): Promise<Editor<E, P>> {
	await load(options.wasm);

	return new Editor(element, options, (...args) => new WebEditor(...args));
}
