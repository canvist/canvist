import { allExtensions } from "@canvist/core/extras";
import collaborationClient from "./examples/collaboration/client.ts?raw";
import collaborationHtml from "./examples/collaboration/index.html?raw";
import collaborationServer from "./examples/collaboration/server.ts?raw";
import editorClient from "./examples/editor/client.ts?raw";
import editorHtml from "./examples/editor/index.html?raw";
import extensionsServer from "./examples/extensions/server.ts?raw";
import nodeClient from "./examples/node/client.ts?raw";
import nodeHtml from "./examples/node/index.html?raw";
import nodeServer from "./examples/node/server.ts?raw";

/**
 * How many extensions the playground can switch: the StarterKit and
 * everything beyond it. Plain data, so the page loads no engine for it.
 */
export const EXTENSION_COUNT = new Set(
	allExtensions.map((extension) => extension.name),
).size;

/**
 * The playground's starting points. Each runs server code, browser code,
 * or both; the files live in `examples/` so they read as code.
 */
export interface PlaygroundExample {
	readonly id: string;
	readonly title: string;
	/** One sentence on what it shows. */
	readonly summary: string;
	readonly server?: string;
	readonly client?: string;
	readonly html?: string;
	/** How many browser peers it starts with. */
	readonly peers: number;
}

export const EXAMPLES: readonly PlaygroundExample[] = [
	{
		id: "editor",
		title: "Editor",
		summary:
			"The browser editor, with a toolbar button for each format the extensions you switch on can toggle.",
		client: editorClient,
		html: editorHtml,
		peers: 1,
	},
	{
		id: "extensions",
		title: "Every extension",
		summary:
			`One document using all ${EXTENSION_COUNT} extensions, built by a server running in this tab, in an editor you can type in.`,
		server: extensionsServer,
		peers: 0,
	},
	{
		id: "collaboration",
		title: "Collaboration",
		summary:
			"A sync server running in this tab, and editors that collaborate through it.",
		server: collaborationServer,
		client: collaborationClient,
		html: collaborationHtml,
		peers: 2,
	},
	{
		id: "node",
		title: "Node server",
		summary:
			"A node:http server that converts Markdown, called with fetch from the page.",
		server: nodeServer,
		client: nodeClient,
		html: nodeHtml,
		peers: 1,
	},
];

export const DEFAULT_EXAMPLE = "editor";

/**
 * What the Extensions panel says while an example's list can be switched.
 * The page renders it, so the panel holds its height before the script runs.
 */
export const SWITCH_NOTE =
	"Switching one rewrites the extension list and the import, and runs the code again.";

/**
 * Whether server code is a sync server, which browser pages join as peers:
 * it uses canvist's collaboration engine or accepts WebSockets. A server
 * that only answers requests (the Node example) has one page, not peers.
 */
export function isSyncServer(code: string): boolean {
	return /@canvist\/collab\b|\bWebSocket\b|\bupgradeWebSocket\b/.test(code);
}
