# Integrate canvist with an agent

This guide is for AI coding agents, and the people who work with them. You'll learn the shortest correct path to add canvist to a project on each platform, why canvist's typed API turns an agent's usual mistakes into compile errors, and how to let an AI in your app edit documents safely. It ends with a checklist and the pitfalls agents hit most.

Machine-readable versions of these docs live at [`/llms.txt`](/llms.txt) (an index) and [`/llms-full.txt`](/llms-full.txt) (every page in one file). The [`canvist` agent skill](https://github.com/canvist/canvist/tree/main/skills/canvist) packages this guide for agents that load skills.

## 1. Check what exists before you write code

Every package below is published at 0.2.2. Don't guess package names. Use this table:

| Target                         | Install                                                                                                                        | Registry              |
| ------------------------------ | ------------------------------------------------------------------------------------------------------------------------------ | --------------------- |
| React                          | `npm install @canvist/react @canvist/web` ([how](../quick-start/react.md))                                                     | npm                   |
| React Native                   | `npm install @canvist/react-native`, plus the `Canvist` pod built from the repo on iOS ([how](../quick-start/react-native.md)) | npm, preview          |
| Vue                            | `npm install @canvist/vue @canvist/web` ([how](../quick-start/vue.md))                                                         | npm                   |
| Browser editor                 | `npm install @canvist/web`: `createEditor` ([how](../quick-start/web.md))                                                      | npm                   |
| Server-side rendering          | `npm install @canvist/ssr @canvist/web` ([how](../quick-start/ssr.md))                                                         | npm                   |
| Node, Deno, Bun, Workers       | `npm install @canvist/headless` ([how](../quick-start/server-typescript.md))                                                   | npm                   |
| CRDT collaboration on a server | `npm install @canvist/collab` ([how](../guides/collaboration.md))                                                              | npm                   |
| Canvas scenes on a server      | `npm install @canvist/scene` ([how](../quick-start/canvas.md))                                                                 | npm                   |
| Design canvas                  | `npm install @canvist/canvas` ([how](../quick-start/canvas.md))                                                                | npm                   |
| Flutter                        | `flutter pub add canvist_flutter`: `CanvistEditor` ([how](../quick-start/flutter.md))                                          | pub.dev               |
| Dart                           | `dart pub add canvist` ([how](../quick-start/server-dart.md))                                                                  | pub.dev               |
| iOS                            | `Canvist` from `github.com/canvist/canvist-swift`: `CanvistView` ([how](../quick-start/ios.md))                                | Swift Package Manager |
| Android                        | `io.github.ifiokjr:canvist-android`: `CanvistView` ([how](../quick-start/android.md))                                          | Maven Central         |
| Desktop: macOS, Windows, Linux | `cargo add canvist canvist_desktop` ([how](../quick-start/desktop.md))                                                         | crates.io             |
| Rust                           | `cargo add canvist` ([how](../quick-start/server-rust.md))                                                                     | crates.io             |
| Lynx                           | `npm install @canvist/lynx`, plus the `Canvist` pod built from the repo on iOS ([how](../quick-start/lynx.md))                 | npm, preview          |

Don't invent packages beyond this table. `@canvist/core` exists too, but it has no WebAssembly: it holds the types and extension descriptors the packages above share, so on its own it can't create a document.

## 2. The minimal integration, per platform

Each path has the same shape: install, build one engine with only the extensions the user asked for, load or create a document, run commands against an explicit selection, export.

### TypeScript

```ts
import { bold, createEngine, heading, link } from "@canvist/headless";

// 1. One engine per process, with only the extensions the product needs.
const engine = await createEngine([bold, heading, link]);

// 2. Load content. JSON for stored documents, Markdown or HTML for imports.
const doc = engine.parse("markdown", "# Welcome\n\nRead the guide");

// 3. Set the selection, then run commands.
doc.select({ path: [1], offset: 9 }, { path: [1], offset: 14 });
doc.commands.setLink({ href: "https://example.com" });

// 4. Export. Store JSON; render HTML.
console.log(doc.export("html"));
// <h1>Welcome</h1><p>Read the <a href="https://example.com">guide</a></p>
```

Verify with `deno check` or `tsc --noEmit`, then run it.

### Rust

```rust
use canvist::headless::Engine;
use canvist::headless::Format;
use canvist::headless::Position;

fn main() -> Result<(), canvist::headless::HeadlessError> {
	let engine = Engine::starter_kit();
	let kit = engine.handles();
	let mut doc = engine.parse(Format::Markdown, "# Welcome\n\nRead the guide")?;

	doc.select_range(&Position::new([1], 9), &Position::new([1], 14))?;
	doc.run(&kit.link.set("https://example.com"))?;

	assert_eq!(
		doc.export(Format::Html),
		r#"<h1>Welcome</h1><p>Read the <a href="https://example.com">guide</a></p>"#
	);
	Ok(())
}
```

Verify with `cargo build`, then `cargo test`.

### Dart and Flutter

```dart
import 'package:canvist/canvist.dart';

Future<void> main() async {
  final builder = EngineBuilder();
  final link = builder.add(Extensions.link);
  final engine = await builder.build();

  final doc = engine.parse(Format.markdown, 'Read the guide');
  doc.select(const Position([0], 9), const Position([0], 14));
  doc.run(link.setLink(href: 'https://example.com'));

  print(doc.export(Format.markdown));
  // Read the [guide](https://example.com)
  doc.dispose();
  engine.dispose();
}
```

In Flutter, import `package:canvist_flutter/canvist_flutter.dart` instead; the API is the same. Verify with `dart analyze`, then `dart run` (the first run compiles Rust, so allow a few minutes).

## 3. Let the compiler catch your mistakes

The most common agent mistake with editor libraries is calling a feature that isn't set up: running `toggleItalic` on an editor without italic, or passing a heading level of 7. Most editors accept those calls and do nothing. canvist rejects them at compile time.

```ts
import { bold, createEngine } from "@canvist/headless";

const engine = await createEngine([bold]);
const doc = engine.create();

function mistakes() {
	// @ts-expect-error: Property 'toggleItalic' does not exist. Italic isn't registered.
	doc.commands.toggleItalic();
	// @ts-expect-error: Property 'setHeading' does not exist. Neither is heading.
	doc.commands.setHeading({ level: 2 });
}
```

When you see `Property 'toggleX' does not exist on type 'Commands<…>'`, the fix is to register the extension in `createEngine([...])`, not to cast. The same holds in Rust and Dart, where commands only exist on the handle that registering an extension returns.

**Never silence these errors** with `as any`, `// @ts-ignore`, or `dynamic`. They are the point. The one place untyped calls belong is data that arrives at runtime, such as a model's tool call, and there the engine checks every call instead (section 4).

## 4. Let an AI in your app edit documents

To give a model in your product the power to edit documents, expose each registered command as a tool. The metadata the types come from also describes every command's arguments, so you can generate tool definitions instead of writing them, and the engine checks every call the model makes:

```ts
import {
	bold,
	createEngine,
	heading,
	isCanvistError,
	type ValueSpec,
} from "@canvist/headless";

const engine = await createEngine([bold, heading]);

/** A JSON Schema for one argument type. */
function schema(type: ValueSpec): Record<string, unknown> {
	switch (type.type) {
		case "bool":
			return { type: "boolean" };
		case "int":
			return { type: "integer", minimum: type.min, maximum: type.max };
		case "float":
			return { type: "number" };
		case "string":
			return type.enum
				? { type: "string", enum: type.enum }
				: { type: "string" };
		case "nullable":
			return { anyOf: [schema(type.of), { type: "null" }] };
		case "list":
			return { type: "array", items: schema(type.of) };
		case "record":
			return {
				type: "object",
				properties: Object.fromEntries(
					type.fields.map((field) => [field.name, schema(field.type)]),
				),
			};
	}
}

// One tool per command the engine registered. `metadata()` carries the descriptions.
const tools = engine.metadata().flatMap((extension) =>
	extension.commands.map((command) => ({
		name: command.name,
		description: command.doc ?? command.name,
		input_schema: {
			type: "object",
			properties: Object.fromEntries(
				command.args.map((arg) => [arg.name, schema(arg.type)]),
			),
			required: command.args.map((arg) => arg.name),
		},
	}))
);
console.log(tools.map((tool) => tool.name).join(", "));
// setParagraph, toggleHeading, setHeading, toggleBold, setBold, unsetBold

// Run a tool call from the model. It arrives as JSON, so the engine checks it at runtime,
// and errors go back to the model as text it can act on.
const doc = engine.parse("text", "Quarterly report");
doc.selectAll();

function runTool(call: string): string {
	const { name, input } = JSON.parse(call);
	try {
		return doc.run(name, input)
			? "done"
			: "the command did not apply at this selection";
	} catch (error) {
		if (!isCanvistError(error)) throw error;
		return `error ${error.code}: ${error.message}`;
	}
}

console.log(runTool('{ "name": "setHeading", "input": { "level": 1 } }'));
// done
console.log(runTool('{ "name": "setHeading", "input": { "level": 9 } }'));
// error invalidArgs: invalid arguments for `setHeading`: `level` must be an integer from 1 to 6
console.log(runTool('{ "name": "toggleItalic", "input": {} }'));
// error unknownName: no command or query is named `toggleItalic`
```

Give the model the document as Markdown or JSON, and the positions it needs, so it can call `select` before each command. Validate the result with `doc.export("json")` before you save it.

## 5. Checklist

- [ ] The platform exists today (section 1). If not, you told the user and chose the closest working path.
- [ ] Installed from the registry in section 1, with every canvist package on the same version.
- [ ] One engine per process, created at startup and shared.
- [ ] Only the extensions the user asked for are registered.
- [ ] Every command runs after an explicit `select`.
- [ ] Positions use block paths and UTF-16 offsets.
- [ ] Stored documents are JSON; imports go through `parse("markdown" | "html", …)`.
- [ ] Errors are narrowed with `isCanvistError` (TypeScript), `HeadlessError::code()` (Rust), or `CanvistException.code` (Dart), and handled by code.
- [ ] Collaborating peers have distinct client ids, and the server seeds shared documents.
- [ ] Type checks and tests pass with no casts or ignores around canvist calls.

## 6. Common pitfalls

- **Inventing packages.** Check section 1. `@canvist/headless` has no collaboration: calls such as `share`, `receiveSync`, and `fromState` are on `@canvist/collab`, and server rendering is `@canvist/ssr`, not `@canvist/headless/ssr`.
- **Byte offsets.** Offsets count UTF-16 code units in every language, including Rust. An emoji is two units. Convert with `text[..byte].encode_utf16().count()` in Rust.
- **Flat positions in nested blocks.** Text inside a list item lives at `[list, item, 0]`, not `[list]`. Selecting a container fails with `invalidPosition`.
- **Running commands without a selection.** Commands apply to the selection. A new document's selection is at its start, which is rarely what you want.
- **Loading foreign JSON without the right extensions.** `fromJson` fails with `schema` if the JSON has blocks you didn't register. Register them, or import through HTML or Markdown, which never fail.
- **Expecting Markdown to keep everything.** Markdown has no underline, so exporting drops it. Store JSON.
- **Rust engines without the basics.** `Engine::new` registers exactly what you add. Add `Document` and `Paragraph`, and `BaseKeymap` for editing keys, or use `Engine::starter_kit()`.
- **Dart binaries that can't find the engine.** Use `dart build cli`, not `dart compile exe`.
- **Forgetting `dispose()` in Dart.** Documents and engines hold native memory. Dispose them in `State.dispose`.
- **Two peers with the same client id.** Their edits collide. Give every peer its own.

## 7. Check behaviour in the browser

You can see what canvist does before you write the integration, and check it after:

- **Every runnable TypeScript sample in these docs has a Run button.** It runs the sample on the page, re-runs it as you edit, and shows what it printed (and whether that matches the comments), with the document it made as the real editor paints it and as HTML, JSON, and Markdown.
- **The [playground](/playground) runs whole integrations in one tab.** Browser code runs in one or more live editors. Server code runs in a worker, on a `localhost` only that tab can reach, so a sync server and its editors collaborate with nothing deployed. A switch for every extension rewrites the code's extension list and import.

Server code in the playground and the docs can import `@canvist/headless` and `@canvist/collab` (and their `/full`), `@canvist/ssr`, `ws`, `node:http`, and `node:events`, and use `Deno.serve`, `Deno.upgradeWebSocket`, `process.env`, and `Buffer`. Browser code can import `@canvist/web` (and `/collab` and `/menus`) and `@canvist/headless`. Its `WebSocket` and `fetch` reach the server realm at `localhost`, and every other address normally. It isn't Node: there's no file system, no package installs, and no other modules.

To check behaviour from a browser automation tool, open `/playground` and call `window.canvistPlayground`, for example through Playwright's `page.evaluate`:

| Call                                   | What it does                                                                                                |
| -------------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| `load(example)`                        | Opens `editor`, `extensions`, `collaboration`, or `node`, runs it, and resolves with the result.            |
| `read(file)`, `write(file, code)`      | Reads or replaces `server.ts`, `client.ts`, or `index.html`. `write` runs everything again.                 |
| `run()`                                | Runs the server, then each browser peer, and resolves with `{ ok, errors, logs, documents, ports }`.        |
| `extensions()`, `setExtensions(names)` | Reads the extensions the code registers, or rewrites its list and import to register `names`, then runs it. |
| `addPeer()`                            | Opens another browser peer running `client.ts`.                                                             |
| `fetch(url, init)`                     | Calls the server realm from the page, as `fetch("http://localhost:3000/convert")`.                          |
| `logs()`, `documents()`                | What every realm printed since the last run, and the server's documents as they are now.                    |

The root element's `data-state` is `running`, `ok`, or `error`, for tools that wait on the page instead.

## Where the skill's evaluations will live

The `canvist` skill in [`skills/canvist`](https://github.com/canvist/canvist/tree/main/skills/canvist) will get an evaluation suite in `skills/canvist/evals/`: real integration tasks that score whether an agent's code compiles, uses only registered extensions, and passes the task's tests.
