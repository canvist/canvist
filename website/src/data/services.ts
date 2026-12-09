/**
 * canvist's hosted services, from docs/src/cloud/readme.md. The software for
 * each is free and self-hostable; the paid product is running it.
 *
 * Status follows that page: Sync and Convert are live in early access
 * (projects set up by hand, billing in Stripe's test mode), History is next.
 * `building` draws a filled dot, `next` a hollow ring.
 */
export type ServiceId = "sync" | "convert" | "history";

export interface Service {
	id: ServiceId;
	name: string;
	tagline: string;
	summary: string;
	status: "building" | "next";
	statusText: string;
	/** What the hosted service does, as short concrete lines. */
	does: string[];
	/** What you would run yourself instead. */
	selfHost: string;
	/** A short example of using it, and what it needs if that isn't obvious. */
	example: {
		label: string;
		code: string;
		lang: "ts" | "bash";
		/** Short markup under the sample (trusted, set as HTML). */
		note?: string;
	};
}

export const services: Service[] = [
	{
		id: "sync",
		name: "Sync",
		tagline: "Real-time collaboration without running a server.",
		summary:
			"A managed relay for canvist’s own CRDT, with persistence, auth, presence and webhooks. Editors and servers on every platform join over canvist’s binary\u00a0sync\u00a0protocol.",
		status: "building",
		statusText: "Early access",
		does: [
			"Relays every edit to every peer in a document",
			"Persists each document between sessions",
			"Carries presence: carets, selections and who is here",
			"Authenticates connections and calls your webhooks on change",
		],
		selfHost:
			"Build the relay from the same source and Dockerfile canvist deploys, and run it on your own infrastructure with the same protocols.",
		example: {
			label: "Connect a browser editor",
			lang: "ts",
			code: `import { connect, createEditor } from "@canvist/web/collab";

const token = await fetch("/api/canvist-token")
  .then((r) => r.text());
const host = document.querySelector("#editor")!;
const editor = await createEditor(host);
const connection = connect(editor, {
  url: "wss://SYNC_HOST/v1/sync",
  room: "team/notes",
  params: { token },
});
await connection.whenSynced();`,
			/* Trusted markup, set as HTML: the code tokens and links are part of the note. */
			note:
				'In 0.2.2 this call speaks <code>y-websocket</code>. Cloud\u00a0Sync’s native protocol comes with the next <code>@canvist/web</code> release (<a href="/docs/guides/collaboration#which-release-has-native-sync">which release has it</a>); until\u00a0then, <a href="/docs/guides/collaboration#use-the-next-release-before-it-ships">build the package from <code>main</code></a>.',
		},
	},
	{
		id: "convert",
		name: "Convert",
		tagline: "JSON, Markdown, HTML and text, one HTTP\u00a0call\u00a0away.",
		summary:
			"A REST API that converts between ProseMirror and TipTap JSON, Markdown, HTML and plain text, using the editor’s StarterKit schema.",
		status: "building",
		statusText: "Early access",
		does: [
			"Converts JSON, Markdown, HTML and plain text in any direction",
			"Uses the StarterKit schema: paragraphs, headings, quotes, code blocks, lists and task lists, rules and line breaks, links and inline marks",
			"Tables, maths and other extensions come later, then DOCX and PDF",
		],
		selfHost:
			"Build the same server from the same source and Dockerfile canvist deploys, and run it next to your app.",
		example: {
			label: "Markdown to canvist JSON",
			lang: "bash",
			code: `curl -X POST https://CONVERT_HOST/v1/convert \\
  -H "Authorization: Bearer $CANVIST_API_KEY" \\
  -H "Content-Type: application/json" \\
  -d '{ "from": "markdown", "to": "json", "input": "Hello **world**" }'`,
		},
	},
	{
		id: "history",
		name: "History",
		tagline: "Every version of every document, kept.",
		summary:
			"Snapshots, named versions and restore for documents on Sync. Scrub back through a document’s life and bring any moment back.",
		status: "next",
		statusText: "Next",
		does: [
			"Takes snapshots of each document",
			"Names the versions you want to keep",
			"Restores any version",
		],
		selfHost:
			"Build the same server from the source canvist deploys and keep every version on your own storage.",
		example: {
			label: "Name and restore a version (provisional API)",
			lang: "ts",
			code: `const v = await history.name(
  "notes/launch-plan",
  "Sent to legal",
);

// Later:
await history.restore("notes/launch-plan", v.id);`,
		},
	},
];

export function serviceById(id: ServiceId): Service {
	const service = services.find((entry) => entry.id === id);
	if (!service) throw new Error(`Unknown service "${id}"`);
	return service;
}
