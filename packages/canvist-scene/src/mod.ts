/**
 * canvist canvas scenes on a server: load scene JSON or binary CRDT state, run
 * canvas commands and inspector edits, and export SVG and PNG with the
 * renderer the canvas draws with.
 *
 * Scenes live in their own WebAssembly module, so document packages such as
 * `@canvist/headless` stay small.
 *
 * ```ts
 * import { createSceneEngine } from "@canvist/scene";
 *
 * const engine = await createSceneEngine();
 * using doc = engine.fromJson({
 * 	type: "canvist-scene",
 * 	version: 1,
 * 	nodes: [{
 * 		type: "page",
 * 		children: [{
 * 			type: "rectangle",
 * 			props: { size: [120, 80], fills: [{ type: "solid", color: "#3b2cf5" }] },
 * 		}],
 * 	}],
 * });
 * const png = doc.exportPng({ scale: 2 });
 * ```
 *
 * @module
 */
import { bundled, loadOnce, type WasmSource } from "@canvist/core";
import type { ExportOptions, NodeId, SceneJson } from "@canvist/core/scene";
import init, { WasmSceneDoc, WasmSceneEngine } from "../wasm/canvist_scene.js";

export {
	type CanvistError,
	isCanvistError,
	type WasmSource,
} from "@canvist/core";
export type * from "@canvist/core/scene";

const BUNDLED = new URL("../wasm/canvist_scene_bg.wasm", import.meta.url);

const loading = loadOnce<WasmSource>(async (source) => {
	await init({ module_or_path: source ?? await bundled(BUNDLED) });
});

/**
 * Load the scene WebAssembly module once. Later calls share the first
 * call's promise, or try again if it failed. Without a source, Node, Deno,
 * and Bun read the bundled file; runtimes without a file system pass the
 * module they imported.
 */
export function loadScene(source?: WasmSource): Promise<void> {
	return loading(source);
}

/** How to create a scene engine. */
export interface SceneEngineOptions {
	/** Allocate node ids, and act as CRDT peer, as this non-zero id. Defaults to 1. */
	readonly client?: number;
	/** Where the scene module comes from; see {@link loadScene}. */
	readonly wasm?: WasmSource;
}

/** Load the scene module and create an engine with every built-in canvas extension. */
export async function createSceneEngine(
	options: SceneEngineOptions = {},
): Promise<SceneEngine> {
	await loadScene(options.wasm);
	return new SceneEngine(options.client ?? 1);
}

/** A set of canvas extensions that creates scenes. Create one with {@link createSceneEngine}. */
export class SceneEngine {
	readonly #wasm: WasmSceneEngine;
	readonly #client: number;

	/** @internal Use {@link createSceneEngine}, which loads the module first. */
	constructor(client: number) {
		this.#client = client;
		this.#wasm = new WasmSceneEngine(client);
	}

	/** Tools, commands, node types, and inspector sections, as Rust reports them. */
	metadata(): unknown {
		return JSON.parse(this.#wasm.metadata());
	}

	/** A scene with one empty page. */
	create(): SceneDoc {
		return new SceneDoc(this.#wasm.create(), this.#client);
	}

	/** A scene from scene JSON, nested or flat. */
	fromJson(json: SceneJson): SceneDoc {
		return new SceneDoc(
			this.#wasm.fromJson(JSON.stringify(json)),
			this.#client,
		);
	}

	/** A scene joined from a peer's encoded CRDT state. It is shared, so it produces updates. */
	fromState(state: Uint8Array): SceneDoc {
		return new SceneDoc(this.#wasm.fromState(state), this.#client);
	}

	/**
	 * A scene joined from a peer's encoded CRDT state.
	 *
	 * @deprecated Use {@link fromState} instead.
	 */
	fromYjs(state: Uint8Array): SceneDoc {
		return this.fromState(state);
	}

	/** Release the engine's memory now rather than when it is collected. */
	[Symbol.dispose](): void {
		this.#wasm.free();
	}
}

/** One scene. Every edit is one undo step. */
export class SceneDoc {
	readonly #wasm: WasmSceneDoc;
	readonly #client: number;

	/** @internal Scenes come from a {@link SceneEngine}. */
	constructor(wasm: WasmSceneDoc, client: number) {
		this.#wasm = wasm;
		this.#client = client;
	}

	/** The scene in the canonical flat form. */
	toJson(): SceneJson {
		return JSON.parse(this.#wasm.toJson());
	}

	/** Run canvas command `name` (see {@link SceneEngine.metadata}) against the selection. */
	run(name: string, args: Readonly<Record<string, unknown>> = {}): void {
		this.#wasm.run(name, JSON.stringify(args));
	}

	/** Select nodes by id, for commands and inspector fields. */
	select(ids: readonly NodeId[]): void {
		this.#wasm.select([...ids]);
	}

	/** The selected nodes' ids. */
	selection(): NodeId[] {
		return this.#wasm.selection();
	}

	/** The inspector for the selection: sections of fields and their values. */
	inspect(): unknown {
		return JSON.parse(this.#wasm.inspect());
	}

	/** Set inspector field `key` on every selected node. */
	setField(key: string, value: unknown): void {
		this.#wasm.setField(key, JSON.stringify(value));
	}

	/** Undo the latest change; returns whether there was one. */
	undo(): boolean {
		return this.#wasm.undo();
	}

	/**
	 * Provide an image asset's pixels, `width` by `height` RGBA8. Exports
	 * draw an image without pixels as a grey placeholder; SVG exports
	 * reference provided images by asset id.
	 */
	addImage(
		asset: string,
		width: number,
		height: number,
		rgba: Uint8Array,
	): void {
		this.#wasm.addImage(asset, width, height, rgba);
	}

	/** The scene, or the nodes `options` names, as an SVG document. */
	exportSvg(options: ExportOptions = {}): string {
		return this.#wasm.exportSvg(JSON.stringify(options));
	}

	/** The scene, or the nodes `options` names, as a PNG image. */
	exportPng(options: ExportOptions = {}): Uint8Array {
		return this.#wasm.exportPng(JSON.stringify(options));
	}

	/** Share the scene as non-zero peer `clientId` (the engine's client by default). */
	share(clientId: number = this.#client): void {
		this.#wasm.share(clientId);
	}

	/** The whole shared scene as one binary CRDT state snapshot. */
	encodeState(): Uint8Array {
		return this.#wasm.encodeState();
	}

	/** Merge a peer's binary CRDT update; returns whether the scene changed. */
	applyUpdate(update: Uint8Array): boolean {
		return this.#wasm.applyUpdate(update);
	}

	/** The binary CRDT updates this scene produced since the last call. */
	takeUpdates(): Uint8Array[] {
		return this.#wasm.takeUpdates();
	}

	/** Release the scene's memory now rather than when it is collected. */
	[Symbol.dispose](): void {
		this.#wasm.free();
	}
}
