import { ConsoleView } from "../sandbox/console-view.ts";
import type { CodeEditor, Language } from "../sandbox/editor.ts";
import {
	type Catalog,
	type ExtensionList,
	readExtensionList,
	writeExtensionList,
} from "../sandbox/extension-list.ts";
import {
	clearPlaygroundHandoff,
	takePlaygroundHandoff,
} from "../sandbox/handoff.ts";
import {
	type BrowserPeer,
	type RealmSource,
	Sandbox,
} from "../sandbox/host.ts";
import type { DocumentPreview } from "../sandbox/preview.ts";
import type {
	Compiled,
	DocSnapshot,
	LogLevel,
	RealmEvent,
	RunError,
} from "../sandbox/protocol.ts";
import {
	EXAMPLES,
	isSyncServer,
	type PlaygroundExample,
	SWITCH_NOTE,
} from "./examples.ts";

/**
 * The playground page: an example's files in editors, the extension
 * switches bound to the code, and a sandbox that runs the server file in a
 * worker and the browser file in one frame per peer. Everything reruns a
 * moment after the code changes.
 *
 * Agents drive it through `window.canvistPlayground` (see
 * {@link PlaygroundApi}), and read `data-state` on the root.
 */

export type FileName = "server.ts" | "client.ts" | "index.html";

const FILES: readonly {
	readonly name: FileName;
	readonly key: "server" | "client" | "html";
	readonly language: Language;
}[] = [
	{ name: "server.ts", key: "server", language: "ts" },
	{ name: "client.ts", key: "client", language: "ts" },
	{ name: "index.html", key: "html", language: "html" },
];

/**
 * One colour per peer: the landing page's Together room hues, dark enough
 * for white text, which collaborative examples put on cursor name tags.
 */
const PEER_COLORS = ["#3B2CF5", "#CE2C31", "#0B7468", "#9A5B00"];
const MAX_PEERS = PEER_COLORS.length;
const RERUN_DELAY_MS = 700;
/** How long browser peers wait for the server to start listening. */
const SERVER_START_MS = 4000;
/** How long `run()` waits for every realm to finish its top level. */
const RUN_TIMEOUT_MS = 20_000;
/**
 * After that, how long the realms must stay quiet before `run()` reports,
 * so what they do just after starting (peers joining, a document snapshot)
 * is in the result. It never waits longer than `QUIET_LIMIT_MS`.
 */
const QUIET_MS = 150;
const QUIET_LIMIT_MS = 1500;

export interface LogEntry {
	/** `server`, or `peer 1` and up. */
	readonly source: string;
	readonly level: LogLevel | "uncaught";
	readonly text: string;
}

export interface RunResult {
	/** Whether every realm's code ran without throwing. */
	readonly ok: boolean;
	readonly errors: readonly {
		readonly source: string;
		readonly file: FileName;
		readonly message: string;
		readonly line?: number;
	}[];
	readonly logs: readonly LogEntry[];
	/** The server's documents, most recently used first. */
	readonly documents: readonly DocSnapshot[];
	/** The ports the server listens on. */
	readonly ports: readonly number[];
}

/** What `window.canvistPlayground` offers people and agents scripting the page. */
export interface PlaygroundApi {
	readonly examples: readonly string[];
	readonly example: string;
	/** Opens an example and runs it. */
	load(example: string): Promise<RunResult>;
	/** A file's code, or `undefined` when the example has no such file. */
	read(file: FileName): string | undefined;
	/** Replaces a file's code and runs everything. */
	write(file: FileName, code: string): Promise<RunResult>;
	run(): Promise<RunResult>;
	/** The extensions the code registers, and whether the switches can change them. */
	extensions(): {
		readonly enabled: readonly string[];
		readonly editable: boolean;
		readonly note: string;
	};
	/** Rewrites the code to register exactly `names`, then runs it. */
	setExtensions(names: readonly string[]): Promise<RunResult>;
	/** Adds a browser peer running the client code. */
	addPeer(): Promise<void>;
	/** `fetch` against the server realm's `localhost`. */
	fetch(input: RequestInfo | URL, init?: RequestInit): Promise<Response>;
	/** Everything printed since the last run started. */
	logs(): readonly LogEntry[];
	/** The server's documents as they are now, most recently used first. */
	documents(): readonly DocSnapshot[];
}

declare global {
	interface Window {
		canvistPlayground?: PlaygroundApi;
	}
}

interface OpenFile {
	readonly name: FileName;
	readonly language: Language;
	readonly tab: HTMLButtonElement;
	readonly panel: HTMLElement;
	readonly originalCode: string;
	precompiled?: Compiled | undefined;
	staticView?: HTMLElement | undefined;
	code: string;
	editor?: CodeEditor | undefined;
	mounting?: Promise<CodeEditor | undefined> | undefined;
	markedLine?: number | undefined;
}

interface MountIntent {
	focus?: boolean | undefined;
	coords?: { x: number; y: number } | undefined;
}

interface Peer {
	readonly slot: number;
	readonly peer: BrowserPeer;
	readonly element: HTMLElement;
	readonly label: string;
}

const loadEditorModule = () => import("../sandbox/editor.ts");
const loadPreviewModule = () => import("../sandbox/preview.ts");

function renderStaticCode(host: HTMLElement, code: string): void {
	const pre = document.createElement("pre");
	const codeEl = document.createElement("code");
	for (const line of code.split("\n")) {
		const span = document.createElement("span");
		span.className = "line";
		span.textContent = line;
		codeEl.append(span);
	}
	pre.append(codeEl);
	host.replaceChildren(pre);
}

function createStaticView(name: FileName, code: string): HTMLElement {
	const view = document.createElement("div");
	view.className = "pg-code__static";
	view.tabIndex = 0;
	view.setAttribute("role", "textbox");
	view.setAttribute("aria-multiline", "true");
	view.setAttribute("aria-label", `${name}, editable`);
	view.setAttribute("aria-describedby", "pg-code-hint");
	renderStaticCode(view, code);
	return view;
}

export function mountPlayground(root: HTMLElement): void {
	const find = <E extends Element>(selector: string): E => {
		const found = root.querySelector<E>(selector);
		if (found === null) {
			throw new Error(`The playground is missing ${selector}`);
		}
		return found;
	};
	const catalog = JSON.parse(root.dataset["catalog"] ?? "{}") as Catalog;
	const precompiled = JSON.parse(
		root.querySelector<HTMLScriptElement>("script[data-precompiled]")
			?.textContent ?? "{}",
	) as Record<string, Compiled>;
	let allPrecompiledLoading: Promise<void> | undefined;
	function ensureAllPrecompiled(): Promise<void> {
		allPrecompiledLoading ??= fetch("/playground/precompiled.json")
			.then((response) => (response.ok ? response.json() : {}))
			.then((all: Record<string, Compiled>) => {
				Object.assign(precompiled, all);
			})
			.catch(() => {});
		return allPrecompiledLoading;
	}
	const tabs = find<HTMLElement>("[data-files]");
	const editors = find<HTMLElement>("[data-editors]");
	const status = find<HTMLElement>("[data-status]");
	const ports = find<HTMLElement>("[data-ports]");
	const peersSection = find<HTMLElement>("[data-peers-section]");
	const peersGrid = find<HTMLElement>("[data-peers]");
	const addPeerButton = find<HTMLButtonElement>("[data-add-peer]");
	const runButton = find<HTMLButtonElement>("[data-run]");
	const clearButton = find<HTMLButtonElement>("[data-clear]");
	const serverDocSection = find<HTMLElement>("[data-server-doc-section]");
	const serverDocHost = find<HTMLElement>("[data-server-doc]");
	const extensionsPanel = find<HTMLElement>("[data-extensions]");
	const extensionsToggle = find<HTMLButtonElement>("[data-extensions-toggle]");
	const extensionsBody = find<HTMLElement>("[data-extensions-body]");
	const extensionNote = find<HTMLElement>("[data-extensions-note]");
	const extensionCount = find<HTMLElement>("[data-extensions-count]");
	const examplePicker = find<HTMLFieldSetElement>(".pg-examples");
	const checkboxes = [
		...root.querySelectorAll<HTMLInputElement>('input[name="extension"]'),
	];

	extensionsToggle.addEventListener("click", () => {
		const nextOpen = !extensionsPanel.hasAttribute("data-open");
		extensionsPanel.toggleAttribute("data-open", nextOpen);
		extensionsBody.hidden = !nextOpen;
		extensionsToggle.setAttribute("aria-expanded", String(nextOpen));
	});

	const log = new ConsoleView(find("[data-console]"));
	const syncClear = () => {
		clearButton.disabled = log.empty;
	};
	syncClear();
	let preview: DocumentPreview | undefined;
	let previewLoading: Promise<DocumentPreview> | undefined;
	let previewEditable = false;
	/** The last successful run's status, before the peer count. */
	let statusBase: string | undefined;
	let emptyPeers: HTMLElement | undefined;
	const sandbox = new Sandbox(onEvent, { fitFrames: true });

	function ensurePreview(): Promise<DocumentPreview> {
		if (preview) return Promise.resolve(preview);
		previewLoading ??= loadPreviewModule().then(({ DocumentPreview }) => {
			preview = new DocumentPreview(serverDocHost, {
				editable: previewEditable,
			});
			return preview;
		});
		return previewLoading;
	}

	let example: PlaygroundExample = EXAMPLES[0]!;
	let files: OpenFile[] = [];
	let loadToken = 0;
	let peers: Peer[] = [];
	let peerCount = 0;
	let runToken = 0;
	let rerun: ReturnType<typeof setTimeout> | undefined;
	let result = emptyResult();
	let onListening: (() => void) | undefined;
	let lastEvent = 0;

	const file = (name: FileName) => files.find((open) => open.name === name);
	const activeFile = () => files.find((open) => !open.panel.hidden) ?? files[0];
	const codeOf = (open: OpenFile) => open.editor?.value ?? open.code;
	const compiledOf = (open: OpenFile): Compiled | undefined =>
		codeOf(open) === open.originalCode ? open.precompiled : undefined;
	const setCodeOf = (open: OpenFile, value: string) => {
		open.code = value;
		if (open.editor) {
			open.editor.setValue(value);
		} else if (open.staticView) {
			renderStaticCode(open.staticView, value);
			if (open.markedLine !== undefined) markStaticLine(open, open.markedLine);
		}
	};
	const markStaticLine = (open: OpenFile, line: number | undefined) => {
		if (!open.staticView) return;
		for (const el of open.staticView.querySelectorAll(".pg-error-line")) {
			el.classList.remove("pg-error-line");
		}
		if (line === undefined || line < 1) return;
		const lines = open.staticView.querySelectorAll(".line");
		lines[line - 1]?.classList.add("pg-error-line");
	};
	const markLineOf = (open: OpenFile, line: number | undefined) => {
		open.markedLine = line;
		if (open.editor) open.editor.markLine(line);
		else markStaticLine(open, line);
	};

	const pendingIntents = new WeakMap<OpenFile, MountIntent>();

	function applyIntent(editor: CodeEditor, intent: MountIntent | undefined) {
		if (!intent?.focus) return;
		if (intent.coords) {
			const pos = editor.view.posAtCoords(intent.coords);
			if (pos !== null) {
				editor.view.dispatch({ selection: { anchor: pos } });
			}
		}
		editor.view.focus();
	}

	function mountEditor(
		open: OpenFile,
		token: number,
		intent?: MountIntent,
	): Promise<CodeEditor | undefined> {
		if (intent?.focus) {
			const prev = pendingIntents.get(open);
			pendingIntents.set(open, {
				focus: true,
				coords: intent.coords ?? prev?.coords,
			});
		}
		if (open.editor) {
			if (intent?.focus) {
				applyIntent(open.editor, intent);
				pendingIntents.delete(open);
			}
			return Promise.resolve(open.editor);
		}
		if (open.mounting) return open.mounting;
		const mounting = loadEditorModule().then(({ createCodeEditor }) => {
			if (token !== loadToken) return undefined;
			if (open.editor) return open.editor;
			const staticView = open.staticView;
			const scrollTop = staticView?.scrollTop ?? 0;
			const hadFocus = staticView !== undefined &&
				staticView.contains(document.activeElement);
			if (hadFocus && !pendingIntents.get(open)?.focus) {
				pendingIntents.set(open, { focus: true });
			}
			const editor = createCodeEditor(open.panel, {
				doc: open.code,
				language: open.language,
				label: `${open.name}, editable`,
				describedBy: "pg-code-hint",
				// The code column is narrow; its comments explain the example, so
				// they wrap rather than run off the edge.
				wrap: true,
				onRun: () => void run(),
				onChange: (value) => {
					open.code = value;
					syncExtensions();
					clearTimeout(rerun);
					rerun = setTimeout(() => void run(), RERUN_DELAY_MS);
				},
			});
			if (open.markedLine !== undefined) editor.markLine(open.markedLine);
			open.editor = editor;
			// Keep the SSR static code visible until CodeMirror finishes its first measure,
			// swapping in one frame with zero flicker or layout shift.
			if (staticView) {
				editor.view.dom.style.position = "absolute";
				editor.view.dom.style.inset = "0";
				const reveal = () => {
					staticView.remove();
					open.staticView = undefined;
					editor.view.dom.style.position = "";
					editor.view.dom.style.inset = "";
					editor.view.dom.style.visibility = "";
					editor.view.scrollDOM.scrollTop = scrollTop;
					const pending = pendingIntents.get(open);
					pendingIntents.delete(open);
					applyIntent(editor, pending);
				};
				editor.view.requestMeasure({
					read: () => undefined,
					write: () => requestAnimationFrame(reveal),
				});
				setTimeout(() => {
					if (open.staticView === staticView) reveal();
				}, 500);
			} else {
				const pending = pendingIntents.get(open);
				pendingIntents.delete(open);
				applyIntent(editor, pending);
			}
			return editor;
		});
		open.mounting = mounting;
		return mounting;
	}

	// Hydrate CodeMirror on first intent over the code pane (hover, click/tap, or keyboard focus),
	// keeping ~117 KiB of CodeMirror off the initial load and out of WASM startup's way.
	editors.addEventListener("pointerenter", () => {
		const active = activeFile();
		if (active && !active.editor) void mountEditor(active, loadToken);
	});
	editors.addEventListener("pointerdown", (event) => {
		const active = activeFile();
		if (active && !active.editor) {
			void mountEditor(active, loadToken, {
				focus: true,
				coords: { x: event.clientX, y: event.clientY },
			});
		}
	});
	editors.addEventListener("focusin", (event) => {
		const target = event.target as HTMLElement | null;
		if (!target?.closest(".pg-code__static")) return;
		const active = activeFile();
		if (active && !active.editor) {
			void mountEditor(active, loadToken, { focus: true });
		}
	});

	// ---------- Examples and files ----------

	function bindTab(open: OpenFile): void {
		open.tab.addEventListener("click", () => select(open.name));
		open.tab.addEventListener("keydown", (event) => {
			const step = event.key === "ArrowRight"
				? 1
				: event.key === "ArrowLeft"
				? -1
				: 0;
			if (step === 0 && event.key !== "Home" && event.key !== "End") return;
			event.preventDefault();
			const index = files.indexOf(open);
			const nextIndex = event.key === "Home"
				? 0
				: event.key === "End"
				? files.length - 1
				: (index + step + files.length) % files.length;
			const target = files[nextIndex];
			if (target) {
				select(target.name);
				target.tab.focus();
			}
		});
	}

	async function load(next: PlaygroundExample): Promise<RunResult> {
		const token = ++loadToken;
		example = next;
		for (const open of files) open.editor?.destroy();
		files = [];
		const adoptSsr = editors.dataset["ssrExample"] === next.id;
		delete editors.dataset["ssrExample"];
		if (!adoptSsr) {
			tabs.replaceChildren();
			editors.replaceChildren();
		}
		const builtin = EXAMPLES.some((candidate) => candidate.id === next.id);
		let missingPrecompiled = false;
		for (const { name, key, language } of FILES) {
			const raw = next[key];
			if (raw === undefined) continue;
			const code = raw.replace(/\n$/, "");
			const compiled = precompiled[`${next.id}/${name}`];
			if (builtin && language === "ts" && compiled === undefined) {
				missingPrecompiled = true;
			}
			const existingTab = adoptSsr
				? tabs.querySelector<HTMLButtonElement>(`[data-file="${name}"]`)
				: null;
			const existingPanel = adoptSsr
				? editors.querySelector<HTMLElement>(`[data-file-panel="${name}"]`)
				: null;
			const existingStatic = existingPanel?.querySelector<HTMLElement>(
				".pg-code__static",
			);
			let tab: HTMLButtonElement;
			let panel: HTMLElement;
			let staticView: HTMLElement;
			if (existingTab && existingPanel && existingStatic) {
				tab = existingTab;
				panel = existingPanel;
				staticView = existingStatic;
			} else {
				tab = document.createElement("button");
				tab.type = "button";
				tab.textContent = name;
				tab.id = `pg-file-${name.replace(".", "-")}`;
				tab.setAttribute("role", "tab");
				panel = document.createElement("div");
				panel.id = `${tab.id}-panel`;
				panel.setAttribute("role", "tabpanel");
				panel.setAttribute("aria-labelledby", tab.id);
				tab.setAttribute("aria-controls", panel.id);
				staticView = createStaticView(name, code);
				panel.append(staticView);
				editors.append(panel);
				tabs.append(tab);
			}
			const open: OpenFile = {
				name,
				language,
				tab,
				panel,
				originalCode: code,
				precompiled: compiled,
				staticView,
				code,
			};
			files.push(open);
			bindTab(open);
		}
		const initial = files[0]?.name ?? "client.ts";
		for (const open of files) {
			const selected = open.name === initial;
			open.tab.setAttribute("aria-selected", String(selected));
			open.tab.tabIndex = selected ? 0 : -1;
			open.panel.hidden = !selected;
		}
		peerCount = next.client === undefined ? 0 : next.peers;
		peersSection.hidden = next.client === undefined;
		// Browser peers keep the server's document; without them it's the one to type in.
		previewEditable = next.client === undefined;
		preview?.setEditable(previewEditable);
		const radio = examplePicker.querySelector<HTMLInputElement>(
			`input[value="${next.id}"]`,
		);
		if (radio) radio.checked = true;
		syncExtensions();
		if (missingPrecompiled) {
			await ensureAllPrecompiled();
			if (token !== loadToken) return snapshot();
			for (const open of files) {
				open.precompiled ??= precompiled[`${next.id}/${open.name}`];
			}
		}
		return run();
	}

	function select(name: FileName): void {
		for (const open of files) {
			const selected = open.name === name;
			open.tab.setAttribute("aria-selected", String(selected));
			open.tab.tabIndex = selected ? 0 : -1;
			open.panel.hidden = !selected;
			if (selected && !open.editor) {
				void mountEditor(open, loadToken);
			}
		}
	}

	function focusLine(name: FileName, line: number): void {
		const open = file(name);
		if (open === undefined) return;
		select(name);
		markLineOf(open, line);
		void mountEditor(open, loadToken).then((editor) => {
			if (!editor) return;
			editor.markLine(line);
			const position = editor.view.state.doc.line(
				Math.max(1, Math.min(line, editor.view.state.doc.lines)),
			).from;
			editor.view.dispatch({
				selection: { anchor: position },
				scrollIntoView: true,
			});
			editor.view.focus();
		});
	}

	examplePicker.addEventListener("change", (event) => {
		const id = (event.target as HTMLInputElement).value;
		const next = EXAMPLES.find((candidate) => candidate.id === id) ??
			handedOver;
		if (next) {
			if (next.id !== "docs") clearPlaygroundHandoff();
			void load(next);
			history.replaceState(
				null,
				"",
				next.id === "docs" ? location.pathname : `?example=${next.id}`,
			);
		}
	});

	// ---------- Running ----------

	async function run(): Promise<RunResult> {
		const token = ++runToken;
		clearTimeout(rerun);
		result = emptyResult();
		log.clear();
		syncClear();
		preview?.clear();
		serverDocSection.hidden = true;
		ports.textContent = "";
		for (const open of files) markLineOf(open, undefined);
		for (const { peer, element } of peers) {
			peer.remove();
			element.remove();
		}
		peers = [];
		emptyPeers?.remove();
		statusBase = undefined;
		setState("running", "Running…");
		const started = performance.now();
		const waits: Promise<void>[] = [];

		const server = file("server.ts");
		if (server) {
			const listening = new Promise<void>((resolve) => {
				onListening = resolve;
			});
			const settled = sandbox.runServer(
				"server.ts",
				codeOf(server),
				compiledOf(server),
			);
			waits.push(settled);
			// Peers connect once the server listens, or has finished starting without listening.
			await Promise.race([settled, listening, delay(SERVER_START_MS)]);
		} else {
			sandbox.stopServer();
		}
		if (token !== runToken) return snapshot();

		for (let index = 0; index < peerCount; index++) {
			waits.push(startPeer().settled);
		}
		updatePeerButton();
		await Promise.race([Promise.all(waits), delay(RUN_TIMEOUT_MS)]);
		await quiet();
		if (token !== runToken) return snapshot();

		const elapsed = Math.round(performance.now() - started);
		if (result.errors.length > 0) {
			const [first] = result.errors;
			setState(
				"error",
				`${first?.source}: ${first?.message}${
					first?.line === undefined
						? ""
						: ` (${first.file}, line ${first.line})`
				}`,
			);
		} else {
			const listening = result.ports.length > 0
				? ` · listening on ${
					result.ports.map((port) => `localhost:${port}`).join(", ")
				}`
				: "";
			statusBase = `Ran in ${elapsed} ms${listening}`;
			setState("ok", `${statusBase}${peerSuffix()}`);
		}
		return snapshot();
	}

	function startPeer(): BrowserPeer {
		const client = file("client.ts");
		if (client === undefined) {
			throw new Error("This example has no browser code");
		}
		emptyPeers?.remove();
		const used = new Set(peers.map((candidate) => candidate.slot));
		let slot = 0;
		while (used.has(slot) && slot < MAX_PEERS) slot++;
		const label = `peer ${slot + 1}`;
		const color = PEER_COLORS[slot % PEER_COLORS.length] ?? PEER_COLORS[0]!;
		const shared = syncs();

		const element = document.createElement("div");
		element.className = "pg-peer";
		element.style.setProperty("--peer", color);
		const head = document.createElement("div");
		head.className = "pg-peer__head";
		const name = document.createElement("span");
		name.textContent = `Peer ${slot + 1}`;
		const remove = document.createElement("button");
		remove.type = "button";
		remove.textContent = "Remove";
		remove.setAttribute("aria-label", `Remove peer ${slot + 1}`);
		head.append(name, remove);
		// A page with no sync server to share has no peers to tell apart or remove.
		head.hidden = !shared;
		element.append(head);
		peersGrid.append(element);
		const htmlFile = file("index.html");
		const peer = sandbox.addBrowser(element, {
			file: "client.ts",
			source: codeOf(client),
			compiled: compiledOf(client),
			html: htmlFile ? codeOf(htmlFile) : "",
			title: shared
				? `Peer ${slot + 1}: client.ts running`
				: "The page: client.ts running",
			params: { name: `Peer ${slot + 1}`, color },
		});
		const entry: Peer = { slot, peer, element, label };
		peers.push(entry);
		remove.addEventListener("click", () => {
			const at = peers.indexOf(entry);
			peer.remove();
			element.remove();
			peers = peers.filter((candidate) => candidate !== entry);
			updatePeerButton();
			if (peers.length === 0) showEmptyPeers();
			focusAfterRemove(at);
			recountPeers();
		});
		return peer;
	}

	/**
	 * Whether the browser pages are peers: they share a sync server, so one
	 * more is worth adding and each can be removed. A page that only calls a
	 * server (the Node example) is one page, not a peer.
	 */
	function syncs(): boolean {
		const server = file("server.ts");
		return server !== undefined && file("client.ts") !== undefined &&
			isSyncServer(codeOf(server));
	}

	/** After a run, the status line keeps count as peers come and go. */
	function recountPeers(): void {
		if (statusBase !== undefined && root.dataset["state"] === "ok") {
			setState("ok", `${statusBase}${peerSuffix()}`);
		}
	}

	function peerSuffix(): string {
		// Peers are only counted where they are peers.
		if (!syncs()) return "";
		if (peers.length > 0) {
			return ` · ${peers.length} ${peers.length === 1 ? "peer" : "peers"}`;
		}
		return " · no peers";
	}

	/**
	 * A removed peer took the focus with it: hand it to the next peer's
	 * Remove, else the one before, else Add a peer, else Run again.
	 */
	function focusAfterRemove(at: number): void {
		const removeAt = (index: number) =>
			peers[index]?.element.querySelector<HTMLButtonElement>(
				".pg-peer__head:not([hidden]) button",
			);
		const target = removeAt(at) ?? removeAt(at - 1) ??
			(!addPeerButton.hidden && !addPeerButton.disabled
				? addPeerButton
				: emptyPeers?.querySelector<HTMLButtonElement>("button"));
		target?.focus();
	}

	/** With every peer removed, the grid says so and offers the way back. */
	function showEmptyPeers(): void {
		if (emptyPeers === undefined) {
			emptyPeers = document.createElement("div");
			emptyPeers.className = "pg-peers-empty";
			const text = document.createElement("p");
			text.textContent = "No peers running. Add one, or run the example again.";
			const again = document.createElement("button");
			again.type = "button";
			again.className = "pg-peers-empty__run";
			again.textContent = "Run again";
			again.addEventListener("click", () => void run());
			emptyPeers.append(text, again);
		}
		peersGrid.append(emptyPeers);
	}

	/** Peers share what a sync server keeps; without one, another peer is the same page again. */
	function updatePeerButton(): void {
		addPeerButton.hidden = !syncs();
		addPeerButton.disabled = file("client.ts") === undefined ||
			peers.length >= MAX_PEERS;
	}

	addPeerButton.addEventListener("click", () => {
		if (peers.length < MAX_PEERS) {
			const behavior = matchMedia("(prefers-reduced-motion: reduce)").matches
				? "auto"
				: "smooth";
			startPeer().frame.scrollIntoView({
				block: "nearest",
				behavior,
			});
		}
		updatePeerButton();
		recountPeers();
	});
	runButton.addEventListener(
		"click",
		() => void run(),
	);
	clearButton.addEventListener(
		"click",
		() => {
			log.clear();
			syncClear();
		},
	);

	async function quiet(): Promise<void> {
		const limit = performance.now() + QUIET_LIMIT_MS;
		while (
			performance.now() < limit && performance.now() - lastEvent < QUIET_MS
		) await delay(QUIET_MS / 3);
	}

	function onEvent(source: RealmSource, event: RealmEvent): void {
		lastEvent = performance.now();
		const peer = source.realm === "browser"
			? peers.find((candidate) => candidate.peer.peer === source.peer)
			: undefined;
		// A removed peer's last words don't belong to this run.
		if (source.realm === "browser" && peer === undefined) return;
		const label = peer?.label ?? "server";
		const fileName: FileName = source.realm === "server"
			? "server.ts"
			: "client.ts";
		switch (event.type) {
			case "log":
				log.log(event.level, event.text, label);
				syncClear();
				result = {
					...result,
					logs: [...result.logs, {
						source: label,
						level: event.level,
						text: event.text,
					}],
				};
				return;
			case "uncaught":
			case "settled":
				if (event.error) failed(label, fileName, event.error);
				return;
			case "listening":
				result = { ...result, ports: [...result.ports, event.port] };
				ports.textContent = result.ports.map((port) => `localhost:${port}`)
					.join("\u00a0· ");
				onListening?.();
				return;
			case "documents": {
				const token = runToken;
				result = { ...result, documents: event.documents };
				serverDocSection.hidden = false;
				void ensurePreview().then((view) => {
					if (token === runToken) view.show(event.documents);
				});
			}
		}
	}

	function failed(source: string, fileName: FileName, error: RunError): void {
		log.error(error, source, (line) => focusLine(fileName, line));
		syncClear();
		const target = file(fileName);
		if (target) markLineOf(target, error.line);
		const entry = error.line === undefined
			? { source, file: fileName, message: error.message }
			: { source, file: fileName, message: error.message, line: error.line };
		result = {
			...result,
			errors: [...result.errors, entry],
			logs: [...result.logs, {
				source,
				level: "uncaught",
				text: error.message,
			}],
		};
		if (root.dataset["state"] !== "running") {
			setState("error", `${source}: ${error.message}`);
		}
	}

	function setState(state: "running" | "ok" | "error", text: string): void {
		root.dataset["state"] = state;
		runButton.toggleAttribute("data-running", state === "running");
		runButton.setAttribute("aria-busy", String(state === "running"));
		status.textContent = text;
	}

	function snapshot(): RunResult {
		return { ...result, ok: result.errors.length === 0 };
	}

	// ---------- Extension switches ----------

	interface Managed {
		readonly open: OpenFile;
		readonly list: ExtensionList;
	}

	function managedFiles(): {
		managed: Managed[];
		reason: string;
		unlisted: boolean;
	} {
		const managed: Managed[] = [];
		let reason = "This example has no code to switch extensions in.";
		// Whether no file has a list at all (a fixed example), rather than a
		// list the switches can't follow (someone's edit).
		let unlisted = true;
		for (const open of files) {
			if (open.name === "index.html") continue;
			const read = readExtensionList(codeOf(open), catalog);
			if (read.ok) managed.push({ open, list: read.list });
			else {
				if (managed.length === 0) reason = read.reason;
				if (read.unlisted !== true) unlisted = false;
			}
		}
		return { managed, reason, unlisted };
	}

	/**
	 * What an example without an extension list runs: every extension when its
	 * code spreads `allExtensions`, otherwise the StarterKit the engine and
	 * editor load by default.
	 */
	function fixedExtensions(
		unlisted: boolean,
	): { names: Set<string>; label: string } | undefined {
		const all = files.some((open) =>
			open.name !== "index.html" && /\ballExtensions\b/.test(codeOf(open))
		);
		if (all) {
			return {
				names: new Set([...catalog.starterKit, ...catalog.extras]),
				label: "every extension",
			};
		}
		return unlisted
			? { names: new Set(catalog.starterKit), label: "the StarterKit" }
			: undefined;
	}

	function syncExtensions(): void {
		const { managed, reason, unlisted } = managedFiles();
		// A fixed example shows what it runs, checked and locked, so the list
		// never reads as "nothing is on". A list someone's edit broke shows why.
		const fixed = managed.length === 0 ? fixedExtensions(unlisted) : undefined;
		const enabled = fixed?.names ?? new Set(managed[0]?.list.names ?? []);
		for (const checkbox of checkboxes) {
			checkbox.checked = enabled.has(checkbox.value);
			checkbox.disabled = managed.length === 0;
		}
		extensionCount.textContent = managed.length === 0 && fixed === undefined
			? ""
			: `${enabled.size} on`;
		extensionNote.textContent = fixed !== undefined
			? `This example runs ${fixed.label}, shown checked. To switch extensions, open the Editor example.`
			: managed.length === 0
			? reason
			: SWITCH_NOTE;
	}

	function setExtensions(names: readonly string[]): boolean {
		const { managed } = managedFiles();
		for (const { open, list } of managed) {
			setCodeOf(
				open,
				writeExtensionList(codeOf(open), list, names, catalog),
			);
		}
		return managed.length > 0;
	}

	for (const checkbox of checkboxes) {
		checkbox.addEventListener("change", () => {
			const { managed } = managedFiles();
			if (
				setExtensions(
					checkboxes.filter((candidate) => candidate.checked).map((candidate) =>
						candidate.value
					),
				)
			) {
				// If CodeMirror is not yet mounted for any modified file, its onChange won't fire.
				if (managed.some(({ open }) => !open.editor)) {
					syncExtensions();
					clearTimeout(rerun);
					rerun = setTimeout(() => void run(), RERUN_DELAY_MS);
				}
			}
		});
	}

	// ---------- Agents ----------

	window.canvistPlayground = {
		examples: EXAMPLES.map((candidate) => candidate.id),
		get example() {
			return example.id;
		},
		load(id) {
			const next = EXAMPLES.find((candidate) => candidate.id === id);
			if (next === undefined) {
				return Promise.reject(
					new Error(
						`No example "${id}". Try ${
							EXAMPLES.map((candidate) => candidate.id).join(", ")
						}.`,
					),
				);
			}
			return load(next);
		},
		read: (name) => {
			const open = file(name);
			return open ? codeOf(open) : undefined;
		},
		write(name, code) {
			const open = file(name);
			if (open === undefined) {
				return Promise.reject(
					new Error(`The "${example.id}" example has no ${name}`),
				);
			}
			setCodeOf(open, code);
			return run();
		},
		run,
		extensions() {
			const { managed } = managedFiles();
			return {
				enabled: managed[0]?.list.names ?? [],
				editable: managed.length > 0,
				note: extensionNote.textContent ?? "",
			};
		},
		setExtensions(names) {
			if (!setExtensions(names)) {
				return Promise.reject(
					new Error(extensionNote.textContent ?? "No extension list to change"),
				);
			}
			return run();
		},
		async addPeer() {
			if (peers.length >= MAX_PEERS) {
				throw new Error(`The playground runs up to ${MAX_PEERS} peers`);
			}
			await startPeer().settled;
			updatePeerButton();
			recountPeers();
		},
		fetch: sandbox.fetch,
		logs: () => result.logs,
		documents: () => result.documents,
	};

	// ---------- Start ----------

	const handoff = takePlaygroundHandoff();
	const handedOver: PlaygroundExample | undefined =
		new URLSearchParams(location.search).get("from") === "docs" && handoff
			? {
				id: "docs",
				title: "From the docs",
				summary: "The sample you opened, as you left it.",
				...handoff,
				peers: handoff.client === undefined ? 0 : 1,
			}
			: undefined;
	if (handedOver) addExampleChoice(examplePicker, handedOver);
	const requested = EXAMPLES.find((candidate) =>
		candidate.id === new URLSearchParams(location.search).get("example")
	);
	void load(
		handedOver ?? requested ??
			EXAMPLES.find((candidate) =>
				candidate.id === root.dataset["defaultExample"]
			) ?? example,
	);
}

/** Adds the docs sample as the first choice, chosen. */
function addExampleChoice(
	picker: HTMLFieldSetElement,
	example: PlaygroundExample,
): void {
	const label = document.createElement("label");
	label.className = "pg-example";
	const input = document.createElement("input");
	input.type = "radio";
	input.name = "example";
	input.value = example.id;
	input.checked = true;
	const title = document.createElement("span");
	title.className = "pg-example__title";
	title.textContent = example.title;
	const summary = document.createElement("span");
	summary.className = "pg-example__summary";
	summary.textContent = example.summary;
	label.append(input, title, summary);
	picker.querySelector("legend")?.after(label);
}

function emptyResult(): Omit<RunResult, "ok"> {
	return { errors: [], logs: [], documents: [], ports: [] };
}

function delay(ms: number): Promise<void> {
	return new Promise((resolve) => setTimeout(resolve, ms));
}
