import { type Dialer, sandboxFetch, sandboxWebSocket } from "./client.ts";
import { fitMirror } from "./mirror.ts";
import {
	BROWSER_MODULES,
	type BrowserModule,
	browserModule,
} from "./modules.ts";
import type { FrameCommand, FrameMessage, RealmEvent } from "./protocol.ts";
import { capturedConsole, runError, runFile } from "./realm.ts";
import { yieldToMain } from "./yield.ts";

/**
 * A browser realm: the page at `/sandbox/frame`, which runs one file of
 * browser code against the markup it's given. Its `localhost` connections
 * are dialled through the page that embeds it, to that page's server realm.
 *
 * It only takes code from the page that embeds it, which is always this
 * site's own: the frame is never pointed at code from anywhere else.
 */

const parentWindow = window.parent;
const post = (message: FrameMessage, transfer: Transferable[] = []) =>
	parentWindow.postMessage(message, location.origin, transfer);
const emit = (event: RealmEvent) => post({ type: "event", event });
let file = "client.ts";

const dial: Dialer = (port, request) => {
	const channel = new MessageChannel();
	post({ type: "dial", port, request }, [channel.port2]);
	return channel.port1;
};

const console = capturedConsole(emit, window.console);
const sockets = new Set<{ close(code?: number, reason?: string): void }>();
Object.assign(window, {
	console,
	WebSocket: sandboxWebSocket(dial, window.WebSocket, sockets),
	fetch: sandboxFetch(dial, window.fetch.bind(window)),
});

/** The page's colour scheme, from its run command. */
let scheme: "light" | "dark" = "light";

interface SwappableEditor {
	readonly element: HTMLElement;
	readonly create: (
		element: HTMLElement,
		options: Record<string, unknown>,
	) => Promise<unknown>;
	readonly options: { theme?: Record<string, unknown>; [key: string]: unknown };
	current: Record<string, unknown>;
	readonly listeners: Map<
		(...args: unknown[]) => void,
		(() => void) | undefined
	>;
	destroyed: boolean;
}

const swappableEditors = new Set<SwappableEditor>();
let swapping = Promise.resolve();

async function swapAllSchemes(nextScheme: "light" | "dark"): Promise<void> {
	for (const entry of swappableEditors) {
		if (entry.destroyed) continue;
		if (entry.options.theme?.["scheme"] !== undefined) continue;
		const old = entry.current;
		const toJson = old["toJson"];
		const destroy = old["destroy"];
		if (typeof toJson !== "function" || typeof destroy !== "function") continue;
		const content = toJson.call(old);
		const selection = old["selection"] as
			| { anchor: unknown; head: unknown }
			| null
			| undefined;
		const hadFocus = entry.element.contains(document.activeElement);
		const caretShown = Boolean(old["focused"]);
		const scrollTop = entry.element.scrollTop;
		destroy.call(old);
		const fresh = (await entry.create(entry.element, {
			...entry.options,
			content,
			theme: { scheme: nextScheme, ...entry.options.theme },
		})) as Record<string, unknown>;
		entry.current = fresh;
		fitMirror(entry.element);
		if (selection && typeof fresh["select"] === "function") {
			(fresh["select"] as (a: unknown, h: unknown) => void)(
				selection.anchor,
				selection.head,
			);
		}
		entry.element.scrollTop = scrollTop;
		if (hadFocus && typeof fresh["focus"] === "function") {
			(fresh["focus"] as () => void)();
		} else if (typeof fresh["setFocused"] === "function") {
			(fresh["setFocused"] as (on: boolean) => void)(caretShown);
		}
		const subscribe = fresh["subscribe"];
		if (typeof subscribe === "function") {
			for (const [listener] of entry.listeners) {
				const unsub = (subscribe as (fn: (...a: unknown[]) => void) => unknown)
					.call(fresh, listener);
				entry.listeners.set(
					listener,
					typeof unsub === "function" ? (unsub as () => void) : undefined,
				);
			}
		}
	}
}

/**
 * Editors in a sample paint in the reader's light or dark scheme, as the
 * site around them does; a sample that passes `theme.scheme` keeps its own.
 * Non-collab editors swap themes in place without reloading the frame,
 * preserving unsaved edits, selection, focus, and scroll position.
 */
function followScheme(
	module: Record<string, unknown>,
	swappable = true,
): Record<string, unknown> {
	const create = module["createEditor"];
	if (typeof create !== "function") return module;
	const createFn = create as (
		element: HTMLElement,
		options: Record<string, unknown>,
	) => Promise<unknown>;
	// The entry's WebAssembly loader (`load`, or `loadCollab` for collab).
	const loader = module["load"] ?? module["loadCollab"];
	return {
		...module,
		createEditor: (
			element: HTMLElement,
			options: { theme?: Record<string, unknown>; wasm?: unknown } = {},
		) =>
			// Each step of an editor's start is a task of its own: the sample's
			// code up to here, the WebAssembly's instantiation, then the editor.
			// Its screen-reader copy then nests under the page's "Browser" heading.
			yieldToMain().then(async () => {
				if (options.wasm === undefined && typeof loader === "function") {
					await loader();
					await yieldToMain();
				}
				const editor = (await createFn(element, {
					...options,
					theme: { scheme, ...options.theme },
				})) as Record<string, unknown>;
				fitMirror(element);
				if (!swappable || typeof editor !== "object" || editor === null) {
					return editor;
				}
				const entry: SwappableEditor = {
					element,
					create: createFn,
					options,
					current: editor,
					listeners: new Map(),
					destroyed: false,
				};
				swappableEditors.add(entry);
				return new Proxy(editor, {
					get(_target, prop) {
						if (prop === "subscribe") {
							return (listener: (...args: unknown[]) => void) => {
								const fn = entry.current["subscribe"];
								const unsub = typeof fn === "function"
									? (fn as (f: (...a: unknown[]) => void) => unknown).call(
										entry.current,
										listener,
									)
									: undefined;
								entry.listeners.set(
									listener,
									typeof unsub === "function"
										? (unsub as () => void)
										: undefined,
								);
								return () => {
									const currentUnsub = entry.listeners.get(listener);
									entry.listeners.delete(listener);
									currentUnsub?.();
								};
							};
						}
						if (prop === "destroy") {
							return () => {
								entry.destroyed = true;
								swappableEditors.delete(entry);
								const fn = entry.current["destroy"];
								if (typeof fn === "function") return fn.call(entry.current);
							};
						}
						const value = Reflect.get(entry.current, prop, entry.current);
						return typeof value === "function"
							? value.bind(entry.current)
							: value;
					},
					set(_target, prop, value) {
						return Reflect.set(entry.current, prop, value, entry.current);
					},
				});
			}),
	};
}

const LOADERS: Record<BrowserModule, () => Promise<unknown>> = {
	"@canvist/web": () =>
		import("@canvist/web").then((m) => followScheme(m, true)),
	"@canvist/web/collab": () =>
		import("@canvist/web/collab").then((m) => followScheme(m, false)),
	"@canvist/web/full": () =>
		import("@canvist/web/full").then((m) => followScheme(m, true)),
	"@canvist/web/menus": () => import("@canvist/web/menus"),
	"@canvist/headless": () => import("@canvist/headless"),
	"@canvist/headless/full": () => import("@canvist/headless/full"),
};

function load(specifier: string): Promise<unknown> | undefined {
	const name = browserModule(specifier);
	return name === undefined ? undefined : LOADERS[name]();
}

window.addEventListener("error", (event) => {
	event.preventDefault();
	emit({
		type: "uncaught",
		error: runError(event.error ?? event.message, file),
	});
});
window.addEventListener("unhandledrejection", (event) => {
	event.preventDefault();
	emit({ type: "uncaught", error: runError(event.reason, file) });
});

new ResizeObserver(() =>
	post({ type: "resize", height: document.documentElement.scrollHeight })
).observe(document.body);

let ran = false;
window.addEventListener("message", (event: MessageEvent<FrameCommand>) => {
	// Only the embedding page, on this site, may run code here, and only once.
	if (event.source !== parentWindow || event.origin !== location.origin) return;
	const command = event.data;
	if (command.type === "scheme") {
		scheme = command.scheme;
		document.documentElement.style.colorScheme = command.scheme;
		swapping = swapping.then(() => swapAllSchemes(command.scheme));
		return;
	}
	if (command.type === "close") {
		// Going away, as a closing tab does: servers hear each socket close.
		for (const socket of sockets) socket.close(1001, "The peer left");
		return;
	}
	if (ran) return;
	ran = true;
	file = command.file;
	scheme = command.scheme;
	document.documentElement.style.colorScheme = command.scheme;
	document.body.innerHTML = command.html;
	runFile({
		file,
		source: command.source,
		console,
		load,
		available: BROWSER_MODULES,
	}).then(
		() => emit({ type: "settled" }),
		(error: unknown) => emit({ type: "settled", error: runError(error, file) }),
	);
});

post({ type: "ready" });
