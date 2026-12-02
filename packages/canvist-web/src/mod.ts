/**
 * The canvist editor for the browser.
 *
 * canvist paints every pixel of the document on a canvas, measured by the
 * browser itself, so the canvas wraps each line exactly where canvist's
 * server-rendered HTML does and hydrating from that HTML moves nothing.
 * Commands, queries, and plugins are typed from what you register: calling
 * one you did not register is a type error.
 *
 * ```ts
 * import { createEditor } from "@canvist/web";
 *
 * const editor = await createEditor(document.querySelector("#editor")!, {
 * 	content: { format: "markdown", input: "Hello **world**" },
 * });
 * editor.select({ path: [0], offset: 0 }, { path: [0], offset: 5 });
 * editor.commands.toggleItalic();
 * ```
 *
 * @module
 */
import type { Extensions, StarterKit } from "@canvist/core";
import { WebEditor } from "../wasm/canvist_web.js";
import { Editor, type EditorOptions } from "./editor.ts";
import { load } from "./load.ts";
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
export { load, type WasmSource } from "./load.ts";
export { CanvasMeasurer, type MeasureListener } from "./measure.ts";
export { detectPlatform, type KeyPlatform } from "./platform.ts";
export type { Plugin, PluginApis, PluginContext, Plugins } from "./plugin.ts";

/**
 * Create an editor that renders into `element`.
 *
 * The element becomes the editor: give it a width (the document wraps to
 * its content box) and, for a scrolling editor, a height and
 * `overflow: auto`. Without a height it grows with the document and the
 * page scrolls. Don't put padding on it; pad a wrapper instead, as with
 * server-rendered `.cv-doc`.
 *
 * ```ts
 * const editor = await createEditor(element, {
 * 	content: { format: "markdown", input: "# Hello" },
 * });
 * editor.commands.toggleBold();
 * ```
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
