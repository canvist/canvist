---
name: canvist
description: Integrate canvist, the plugin-based rich-text editor with a Rust core, into an app. Use when a task mentions canvist, @canvist/headless, @canvist/collab, @canvist/ssr, the canvist crate, canvist_headless, canvist_flutter, or asks to add a rich-text editor, convert between ProseMirror/TipTap JSON, HTML, and Markdown, run editor commands on a server, or sync documents with Yjs using canvist.
---

# canvist

canvist is a rich-text editor you compose from extensions (bold, headings, lists, tasks, links, …). One Rust core runs everywhere; each platform gets a thin binding. Its APIs are typed by the extensions you register, so calling an unregistered extension is a compile error. Lean on that: it is how you avoid the most common editor-integration bugs.

Full docs for agents: `/llms-full.txt` on the docs site, or `docs/src` in https://github.com/canvist/canvist. The human-readable version of this skill is `docs/src/agents/readme.md`.

## 1. Check the platform exists

Every package is published at 0.2.2; keep all canvist packages on the same version. Until 1.0, a minor release can change APIs.

| Target                   | Package                 | Install                                                                                                                                                                                               |
| ------------------------ | ----------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| React                    | `@canvist/react`        | `npm install @canvist/react @canvist/web`                                                                                                                                                             |
| React Native             | `@canvist/react-native` | Preview: `npm install @canvist/react-native`; Android pulls `canvist-android` from Maven Central; on iOS build the `Canvist` pod with `platforms/apple/build.sh` from tag `v0.2.2` and add it by path |
| Vue                      | `@canvist/vue`          | `npm install @canvist/vue @canvist/web`                                                                                                                                                               |
| Browser editor           | `@canvist/web`          | `npm install @canvist/web`; `createEditor(element, options)`                                                                                                                                          |
| Server-side rendering    | `@canvist/ssr`          | `npm install @canvist/ssr @canvist/web`. `createRenderer({ theme }).html(content, { width })`                                                                                                         |
| Node, Deno, Bun, Workers | `@canvist/headless`     | `npm install @canvist/headless` (Deno: `deno add npm:@canvist/headless`)                                                                                                                              |
| Yjs collaboration (JS)   | `@canvist/collab`       | `npm install @canvist/collab`. Same API plus `fromYjs` and the collaboration calls                                                                                                                    |
| Canvas scenes on servers | `@canvist/scene`        | `npm install @canvist/scene`. `createSceneEngine()`, `fromJson(scene)`, `exportSvg()`, `exportPng()`                                                                                                  |
| Design canvas            | `@canvist/canvas`       | `npm install @canvist/canvas`; `mountCanvas(canvas, { scene })`                                                                                                                                       |
| Flutter                  | `canvist_flutter`       | `flutter pub add canvist_flutter` (needs a Rust toolchain). `CanvistEditor` plus a `CanvistController`                                                                                                |
| Dart                     | `canvist`               | `dart pub add canvist` (needs a Rust toolchain)                                                                                                                                                       |
| iOS                      | `Canvist` Swift package | Swift Package Manager: `https://github.com/canvist/canvist-swift`, from `0.2.2`. `CanvistView` (UIKit), `CanvistEditor` (SwiftUI)                                                                     |
| Android                  | `canvist-android`       | `implementation("io.github.ifiokjr:canvist-android:0.2.2")` from Maven Central. `CanvistView` (Views, Compose)                                                                                        |
| Desktop                  | `canvist_desktop`       | `cargo add canvist canvist_desktop`                                                                                                                                                                   |
| Rust                     | `canvist`               | `cargo add canvist` (features `collab`, `ssr`)                                                                                                                                                        |
| Lynx                     | `@canvist/lynx`         | Preview: `npm install @canvist/lynx`; Android pulls `canvist-android` from Maven Central; on iOS build the `Canvist` pod from tag `v0.2.2`; register `CanvistLynxModule` and `CanvistLynx.behavior()` |

These **do not exist**: `@canvist/headless/ssr` and `@canvist/headless/scene` (use `@canvist/ssr` and `@canvist/scene`). `@canvist/headless` has no Yjs: `share`, `fromYjs`, `receiveSync`, and the other collaboration calls are only on `@canvist/collab`. `@canvist/core` exists but has no WebAssembly; it holds the types and extension descriptors the other packages share, so import `createEngine` from `@canvist/headless` or `@canvist/collab`. If asked for something else, say so and offer the closest working path.

## 2. Integrate

Always the same shape: one engine with only the needed extensions, load or create a document, `select`, run commands, export.

```ts
import { bold, createEngine, heading, link } from "@canvist/headless";

const engine = await createEngine([bold, heading, link]); // once per process
const doc = engine.parse("markdown", "# Welcome\n\nRead the guide");

doc.select({ path: [1], offset: 9 }, { path: [1], offset: 14 });
doc.commands.setLink({ href: "https://example.com" });

console.log(doc.export("html"));
// <h1>Welcome</h1><p>Read the <a href="https://example.com">guide</a></p>
```

```rust
use canvist::headless::Engine;
use canvist::headless::Format;
use canvist::headless::Position;

fn main() -> Result<(), canvist::headless::HeadlessError> {
	let engine = Engine::starter_kit();
	let kit = engine.handles();
	let mut doc = engine.parse(Format::Markdown, "Hello world")?;

	doc.select_range(&Position::new([0], 6), &Position::new([0], 11))?;
	doc.run(&kit.bold.toggle())?;

	assert_eq!(doc.export(Format::Markdown), "Hello **world**");
	Ok(())
}
```

```dart
import 'package:canvist/canvist.dart';

Future<void> main() async {
  final (:engine, :kit) = await Engine.starterKit();
  final doc = engine.parse(Format.markdown, 'Hello world');

  doc.select(const Position([0], 6), const Position([0], 11));
  doc.run(kit.bold.toggleBold());

  print(doc.export(Format.markdown));
  // Hello **world**
  doc.dispose();
}
```

Key API, same in every language (Rust is snake_case):

- Engine: `createEngine([...])` / `Engine::new(|b| …)` / `EngineBuilder().add(...)`; `parse(format, text)`, `fromJson(json)`, `create()`, `fromYjs(state, clientId)` (TypeScript: `@canvist/collab` only), `restore(snapshot)`.
- Doc: `select(anchor, head?)`, `selectAll()`, `commands.X()` / `run(handle.x())`, `can.X()`, `query.X()`, `insertText`, `typeText`, `press("Mod-b")`, `paste(format, text)`, `undo`, `redo`, `export(format)`, `toJson()`, `snapshot()`.
- Collaboration (TypeScript: `@canvist/collab`, not `@canvist/headless`): `share(clientId)`, `encodeState()`, `applyUpdate(u)`, `takeUpdates()`, `syncStart()`, `receiveSync(msg)` → `{ reply, broadcast }`, `flushSync()`, `validate()`.
- Formats: `json` (ProseMirror/TipTap JSON; must fit the schema), `html` and `markdown` (never fail; unknown content falls back to paragraphs), `text`.
- Extensions (TypeScript names): `heading`, `blockquote`, `codeBlock`, `hardBreak`, `horizontalRule`, `bulletList`, `orderedList`, `listItem`, `taskList`, `bold`, `italic`, `underline`, `strike`, `code`, `link`, `history`, `trailingNode`. `createEngine()` with no list is the whole StarterKit. Commands follow TipTap names: `toggleBold`, `setHeading({ level })`, `setLink({ href })`, `toggleTaskList`, `sinkListItem`, …

## 3. Verify

- TypeScript: `deno check` or `tsc --noEmit`, then run.
- Rust: `cargo build`, then `cargo test`.
- Dart: `dart analyze`, then `dart run` (the first run compiles Rust; allow minutes).

If the compiler says `Property 'toggleX' does not exist on type 'Commands<…>'`, register the extension. **Never** cast with `as any`, `@ts-ignore`, or `dynamic` to get past it. Untyped calls are only for data arriving at runtime (a model's tool call parsed from JSON); the engine validates those and throws `CanvistError` with a code.

## 4. Checklist

- [ ] The platform exists (section 1), or you told the user it doesn't.
- [ ] Installed from the registry (section 1), every canvist package on the same version.
- [ ] One engine, created once, with only the requested extensions.
- [ ] Every command runs after an explicit `select`.
- [ ] Positions are `{ path, offset }`: block path, UTF-16 offset.
- [ ] Stored documents are JSON.
- [ ] Errors handled by code: `isCanvistError(e) && e.code` (TS), `e.code()` (Rust), `e.code` (Dart).
- [ ] Collaborating peers use distinct client ids; the server seeds and `share`s documents.
- [ ] Type check and tests pass with no casts around canvist calls.

## 5. Pitfalls

- Offsets are UTF-16 code units in every language, Rust included. Emoji count as two.
- Text in a list item is at `[list, item, 0]`. Selecting a container path fails with `invalidPosition`.
- `fromJson` fails with `schema` for unregistered blocks. Register them, or import via HTML/Markdown.
- Markdown export drops underline. Store JSON.
- Rust `Engine::new` registers only what you add: include `Document`, `Paragraph`, and `BaseKeymap`, or use `Engine::starter_kit()`.
- Dart: `dispose()` docs and engines; build binaries with `dart build cli`, not `dart compile exe`.
- Custom extensions exist only in Rust; TypeScript and Dart register StarterKit extensions by name.

## Evaluations

The eval suite for this skill will live in `skills/canvist/evals/`: integration tasks scored on whether the agent's code compiles, uses only registered extensions, and passes the task's tests.
