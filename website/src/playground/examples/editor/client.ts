import {
	blockquote,
	bold,
	bulletList,
	createEditor,
	heading,
	history,
	italic,
	link,
	listItem,
} from "@canvist/web";

const element = document.querySelector<HTMLElement>("#editor")!;
const toolbar = document.querySelector<HTMLElement>("#toolbar")!;

// Switch extensions in the Extensions panel: the
// list below changes, and so does what the document
// can hold. Strike, task lists, and code blocks are
// off, so their Markdown stays plain text until you
// switch them on. One beyond the StarterKit moves
// the import to @canvist/web/full.
const editor = await createEditor(element, {
	extensions: [
		heading,
		blockquote,
		bulletList,
		listItem,
		bold,
		italic,
		link,
		history,
	],
	content: {
		format: "markdown",
		input: [
			"## Switch extensions on and off",
			"",
			"**Bold**, *italic*, and ~~struck~~ text only look that way while their extensions are on.",
			"",
			"- A bullet list",
			"- with two items",
			"",
			"* [ ] And a task, once Task list is on",
			"",
			"> Type `## ` at the start of a line for a heading.",
			"",
			"```",
			"code, with Code block on",
			"```",
		].join("\n"),
	},
	label: "Playground editor",
});

// A button for every toggle the registered extensions bring, so the
// toolbar grows and shrinks with the list above. A toggle with a matching
// `is…` query (toggleBold and isBold) takes no arguments and can show
// whether it is on; the others, like toggleHeading, need a value.
const queries = new Set(
	editor.extensions.flatMap((extension) =>
		extension.queries.map((query) => query.name)
	),
);
const toggles = editor.extensions
	.flatMap((extension) => extension.commands)
	.filter((command) =>
		command.name.startsWith("toggle") &&
		queries.has(`is${command.name.slice("toggle".length)}`)
	)
	.map((command) => {
		const name = command.name.slice("toggle".length);
		// "BulletList" reads "Bullet list" on the button.
		const words = name.replace(/(?<=[a-z\d])(?=[A-Z])/g, " ").toLowerCase();
		const button = document.createElement("button");
		button.type = "button";
		button.textContent = words.charAt(0).toUpperCase() + words.slice(1);
		button.addEventListener("click", () => {
			editor.run(command.name);
			editor.focus();
		});
		return {
			button,
			command: command.name,
			query: queries.has(`is${name}`) ? `is${name}` : undefined,
			disabled: false,
			pressed: "",
		};
	});
toolbar.replaceChildren(...toggles.map(({ button }) => button));

let pending = false;
function refresh() {
	pending = false;
	for (const toggle of toggles) {
		const disabled = !editor.can[toggle.command]();
		if (toggle.disabled !== disabled) {
			toggle.disabled = disabled;
			toggle.button.disabled = disabled;
		}
		if (toggle.query) {
			const pressed = String(editor.ask(toggle.query));
			if (toggle.pressed !== pressed) {
				toggle.pressed = pressed;
				toggle.button.setAttribute("aria-pressed", pressed);
			}
		}
	}
}
editor.subscribe(() => {
	if (pending) return;
	pending = true;
	requestAnimationFrame(refresh);
});
refresh();
