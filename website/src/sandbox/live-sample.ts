import docsLiveCssUrl from "../styles/docs-live.css?url";
import sandboxCssUrl from "../styles/sandbox.css?url";
import { ConsoleView } from "./console-view.ts";
import { createCodeEditor } from "./editor.ts";
import { expectedOutput } from "./expected.ts";
import { savePlaygroundHandoff } from "./handoff.ts";
import { type BrowserPeer, type RealmSource, Sandbox } from "./host.ts";
import type { Realm } from "./modules.ts";
import type { DocumentPreview } from "./preview.ts";
import type { RealmEvent } from "./protocol.ts";

/**
 * A docs sample, made live: its code in an editor, run on the page as it
 * changes, with what it printed and the document it made beneath it.
 * Server samples run in a worker; browser samples run in a frame, against
 * the markup in the `html` sample before them.
 */

// Attach sandbox & live-sample styles once when live-sample.ts is dynamically loaded
// (on Run hover/focus/click), keeping ~9 KB of unused CSS out of static docs pages.
if (typeof document !== "undefined") {
	for (const href of [sandboxCssUrl, docsLiveCssUrl]) {
		if (!document.querySelector(`link[href="${href}"]`)) {
			const link = document.createElement("link");
			link.rel = "stylesheet";
			link.href = href;
			document.head.append(link);
		}
	}
}

const RERUN_DELAY_MS = 600;
const DEFAULT_MARKUP = '<div id="editor"></div>';
/** Numbers each sample's hint, so its editor can point at it. */
let samples = 0;

const loadPreviewModule = () => import("./preview.ts");

export interface LiveSampleOptions {
	/** The `.docs-code` frame around the sample. */
	readonly frame: HTMLElement;
	readonly pre: HTMLPreElement;
	readonly realm: Realm;
	/** The markup the sample runs against, for browser samples. */
	readonly html: string | undefined;
}

export function mountLiveSample(options: LiveSampleOptions): void {
	const { frame, pre, realm } = options;
	const original = pre.innerText.replace(/\n$/, "");
	const html = withEditorElement(options.html ?? "");
	const file = realm === "server" ? "sample.ts" : "client.ts";

	frame.classList.add("docs-live");
	frame.dataset["realm"] = realm;
	const editorHost = element("div", "docs-live__editor");
	const bar = element("div", "docs-live__bar");
	const status = element("p", "docs-live__status");
	status.setAttribute("role", "status");
	const reset = button("Reset", "docs-live__action");
	const open = button("Open in playground", "docs-live__action");
	// Tab indents in the editor, so the way out is said where it can be seen.
	const hint = element("p", "docs-live__hint");
	hint.id = `docs-live-hint-${++samples}`;
	hint.innerHTML = "<kbd>Esc</kbd> then <kbd>Tab</kbd> leaves the code";
	bar.append(status, hint, reset, open);
	const output = element("div", "docs-live__output");
	const consoleHost = element("div", "docs-live__console");
	const previewHost = element("div", "");
	const browserHost = element("div", "docs-live__browser");
	output.append(
		...(realm === "server"
			? [consoleHost, previewHost]
			: [browserHost, consoleHost]),
	);

	// The highlighted block stays, hidden, so the Copy button copies the code as edited.
	pre.hidden = true;
	pre.after(editorHost, bar, output);

	const sandbox = new Sandbox(onEvent, { fitFrames: true });
	let preview: DocumentPreview | undefined;
	let previewLoading: Promise<DocumentPreview> | undefined;
	function ensurePreview(): Promise<DocumentPreview> {
		if (preview) return Promise.resolve(preview);
		previewLoading ??= loadPreviewModule().then(({ DocumentPreview }) => {
			preview = new DocumentPreview(previewHost, { editable: true });
			return preview;
		});
		return previewLoading;
	}
	const log = new ConsoleView(consoleHost, (line) => {
		editor.markLine(line);
		const clamped = Math.max(1, Math.min(line, editor.view.state.doc.lines));
		const info = editor.view.state.doc.line(clamped);
		editor.view.dispatch({
			selection: { anchor: info.from },
			scrollIntoView: true,
		});
		editor.view.focus();
	});
	let peer: BrowserPeer | undefined;
	let run = 0;
	let started = 0;
	let runSettled = false;
	let sawDocuments = false;
	let timer: ReturnType<typeof setTimeout> | undefined;

	const syncReset = () => {
		reset.disabled = editor.value === original;
	};

	const editor = createCodeEditor(editorHost, {
		doc: original,
		language: "ts",
		label: "Sample code, live: it runs as you edit",
		describedBy: hint.id,
		onRun: () => start(),
		onChange: (value) => {
			pre.querySelector("code")!.textContent = value;
			syncReset();
			clearTimeout(timer);
			timer = setTimeout(start, RERUN_DELAY_MS);
		},
	});
	syncReset();

	reset.addEventListener("click", () => {
		if (reset.disabled) return;
		editor.setValue(original);
		syncReset();
		start();
	});
	open.addEventListener("click", () => {
		savePlaygroundHandoff(
			realm === "server"
				? { server: editor.value }
				: { client: editor.value, html },
		);
		location.assign("/playground?from=docs");
	});

	function start(): void {
		clearTimeout(timer);
		run++;
		started = performance.now();
		runSettled = false;
		sawDocuments = false;
		log.clear();
		editor.markLine(undefined);
		setStatus("running", "Running…");
		if (realm === "server") {
			void sandbox.runServer(file, editor.value);
			return;
		}
		peer?.remove();
		peer = sandbox.addBrowser(browserHost, {
			file,
			source: editor.value,
			html,
			title: "Live sample",
		});
	}

	function onEvent(source: RealmSource, event: RealmEvent): void {
		// A browser sample's frame stays after it settles, and can keep printing.
		if (source.realm === "browser" && source.peer !== peer?.peer) return;
		switch (event.type) {
			case "log":
				log.log(event.level, event.text);
				return;
			case "uncaught":
				log.error(event.error);
				editor.markLine(event.error.line);
				setStatus(
					"error",
					event.error.line === undefined
						? "Failed"
						: `Failed on line ${event.error.line}`,
				);
				return;
			case "documents": {
				const thisRun = run;
				sawDocuments = true;
				void ensurePreview().then((view) => {
					if (thisRun === run) view.show(event.documents);
				});
				return;
			}
			case "listening":
				log.note(`Listening on localhost:${event.port} in this tab`);
				return;
			case "settled":
				settled(event.error);
		}
	}

	function settled(
		error: { message: string; line?: number } | undefined,
	): void {
		if (runSettled) return;
		runSettled = true;
		const thisRun = run;
		const elapsed = Math.round(performance.now() - started);
		if (realm === "server" && !sawDocuments) preview?.clear();
		if (error) {
			log.error(error);
			editor.markLine(error.line);
			setStatus(
				"error",
				error.line === undefined ? "Failed" : `Failed on line ${error.line}`,
			);
			return;
		}
		const expected = expectedOutput(editor.value);
		const printed = log.printed;
		if (expected === undefined) setStatus("ok", `Ran in ${elapsed} ms`);
		else if (printed.join("\n").trimEnd() === expected.join("\n")) {
			setStatus("ok", `Ran in ${elapsed} ms and printed what the comments say`);
		} else {setStatus(
				"differs",
				`Ran in ${elapsed} ms, but printed something other than the comments say`,
			);}
		if (thisRun === run && log.empty && realm === "server" && !sawDocuments) {
			log.note("Nothing printed");
		}
	}

	function setStatus(
		state: "running" | "ok" | "differs" | "error",
		text: string,
	): void {
		frame.dataset["state"] = state;
		status.textContent = text;
	}

	start();
	editor.view.focus();
}

/** The sample's markup, with the `#editor` element browser samples query for when it has none. */
function withEditorElement(markup: string): string {
	return /\bid=["']editor["']/.test(markup)
		? markup
		: `${markup}${markup ? "\n" : ""}${DEFAULT_MARKUP}`;
}

function element<K extends keyof HTMLElementTagNameMap>(
	tag: K,
	className: string,
): HTMLElementTagNameMap[K] {
	const node = document.createElement(tag);
	if (className) node.className = className;
	return node;
}

function button(text: string, className: string): HTMLButtonElement {
	const node = element("button", className);
	node.type = "button";
	node.textContent = text;
	return node;
}
