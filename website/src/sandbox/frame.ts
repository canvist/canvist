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

/**
 * Editors in a sample paint in the reader's light or dark scheme, as the
 * site around them does; a sample that passes `theme.scheme` keeps its own.
 * An app passes `theme: { scheme }` itself. Each editor's screen-reader copy
 * is fitted under the page's headings, as the preview's is.
 */
function followScheme(
	module: Record<string, unknown>,
): Record<string, unknown> {
	const create = module["createEditor"];
	if (typeof create !== "function") return module;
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
				const editor: unknown = await create(element, {
					...options,
					theme: { scheme, ...options.theme },
				});
				fitMirror(element);
				return editor;
			}),
	};
}

const LOADERS: Record<BrowserModule, () => Promise<unknown>> = {
	"@canvist/web": () => import("@canvist/web").then(followScheme),
	"@canvist/web/collab": () => import("@canvist/web/collab").then(followScheme),
	"@canvist/web/full": () => import("@canvist/web/full").then(followScheme),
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
