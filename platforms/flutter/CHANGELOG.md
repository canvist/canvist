# Changelog

All notable changes to this project will be documented in this file. This changelog is managed by [monochange](https://github.com/monochange/monochange).

## [0.3.1](https://github.com/canvist/canvist/releases/tag/v0.3.1) (2026-12-14)

<details>
<summary><strong>⚡ Performance</strong></summary>

#### Shrink Dart native library 72% and decouple Flutter caret blink from layout and semantics

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #321](https://github.com/canvist/canvist/pull/321)

- Pass size-optimized Cargo release flags (`opt-level=s`, `lto=fat`, `codegen-units=1`, `panic=abort`, `strip=symbols`, `build-override.strip=none`) from `platforms/dart/hook/build.dart` and disable unused `flutter_rust_bridge` default features in `platforms/dart/rust/Cargo.toml`, cutting `libcanvist_dart.so` from 11.45 MB (3.71 MB gzip) to 3.20 MB (1.54 MB gzip) and locking the regression budget in `tools/bench/size.json`.
- Cache the rendered `DisplayList` inside `canvist_dart` so unchanged frames allocate no `ViewItem`s and changed frames avoid cloning `ViewDisplay`, remove per-font `RegExp` allocation and `String.runes` overhead in Dart, and cache `EditorView.fonts`.
- Decouple Flutter's caret blink (`showCaret`) from layout and semantics invalidation so blinking only repaints instead of triggering `performLayout`, FRB `setCaretOn`, and `document.plain_text()` semantics rebuilds; reuse `Paint` objects in `DisplayPainter`, cache resolved font families in `CanvistFonts`, and avoid per-grapheme substring allocation in `ParagraphMeasurer`.

</details>

## [0.3.0](https://github.com/canvist/canvist/releases/tag/v0.3.0) (2026-12-09)

### 🚀 Feature

#### Native CRDT ergonomics across Rust, WASM, TypeScript, Dart, Flutter, and UniFFI

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #284](https://github.com/canvist/canvist/pull/284)

Expose uniform, idiomatic native CRDT APIs across every downstream language binding after migrating off `yrs`:

- **Rust (`canvist`, `canvist_headless`, `canvist_ffi`):** re-export `canvist::crdt` behind the `collab` feature, add `SceneEngine::from_state` matching `Engine::from_state`, and update UniFFI (`canvist_ffi`) Swift/Kotlin bindings and docs for `canvist_crdt` and `canvist-sync` v1.
- **WASM & TypeScript (`@canvist/collab`, `@canvist/scene`, `@canvist/web`, `@canvist/core`):** add `fromState`, `joinMessage`, and `joinSync` on `CollabEngine`, add `fromState` on `SceneEngine` (keeping `fromYjs` as a deprecated alias), fix `@canvist/web`'s `randomClientId()` to guarantee non-zero `PeerId`s, and drop `yjs` / `y-protocols` / `y-websocket` / `lib0` devDependencies and test harnesses.
- **Dart & Flutter (`dart:canvist`, `canvist_flutter`):** add `Engine.fromState`, `Engine.joinMessage()`, and `Engine.joinSync()` matching Rust and TypeScript ergonomics, keeping `fromYjs` as a `@Deprecated` alias.
- **WASM32 cleanup (`canvist_crdt`):** box `RemovedInline::Embed`'s `Value` payload to shrink the enum and eliminate `variant-size-differences` on `wasm32-unknown-unknown`.

## [0.2.2](https://github.com/canvist/canvist/releases/tag/v0.2.2) (2026-11-25)

<details>
<summary><strong>🧪 Testing</strong></summary>

- **Drop device journeys from the Flutter example.** The package script runs widget tests. The example no longer includes device integration tests or Patrol journeys. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #266](https://github.com/canvist/canvist/pull/266)

</details>

## [0.2.1](https://github.com/canvist/canvist/releases/tag/v0.2.1) (2026-11-07)

### Changed

- **No package-specific changes were recorded; `canvist_flutter` was updated to 0.2.1 as part of group `sdk`.**

## [0.2.0](https://github.com/canvist/canvist/releases/tag/v0.2.0) (2026-11-04)

### 🚀 Feature

#### Add CanvistEditor, a rich-text editor widget painted from the Rust layout

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #167](https://github.com/canvist/canvist/pull/167)

`canvist_flutter` is now an editor, not just the engine:

- `CanvistEditor` paints canvist's Rust layout with a `DisplayPainter`, measured by `ParagraphMeasurer` with Flutter's own text engine, so lines wrap where Flutter draws them. Only the viewport is laid out, and shaped text runs are cached.
- Input:
  - Text arrives through a delta-model `TextInputClient` that edits the block holding the caret. That covers IME composition, autocorrect, and dictation, and Backspace and Enter from soft keyboards join and split blocks.
  - Hardware keys run the extensions' key bindings.
  - Touch devices get selection handles and the adaptive toolbar.
  - Mouse and trackpad support drag, double click, triple click, shift-click, and a right-click menu.
  - Copy and paste keep formatting within the editor.
- Undo and redo, scrolling that keeps the caret in view, accessibility semantics (text field value, selection, and actions), dark mode, and text scaling. Assistive technology and UI automation that set the field's whole text get the smallest edit, so formatting survives.
- `CanvistController` holds the document and runs typed commands and queries from the engine's handles. It applies Yjs updates and y-sync messages, notifying listeners on every change. `CanvistController.keyPlatform` makes `Mod` Cmd on Apple devices.
- `CanvistStyle` and `CanvistFonts` choose fonts, size, and line height.
- The example app is a full editor with a formatting toolbar and a two-peer collaboration demo.
- Tests:
  - Widget tests cover text input, IME, keys, mouse and touch selection, the toolbar, scrolling, semantics, collaboration, and fast typing.
  - Golden tests compare the editor's layout and pixels with server rendering, both from the painter and from the live widget.
  - Integration tests run on the iOS Simulator and an Android emulator.
  - Patrol tests drive the example app through the device: the platform keyboard, native taps and swipes, long presses, the toolbar, two peers, and system dark mode. They also compare the editor's on-device pixels with server rendering.
  - Keystroke-to-frame budgets run on the host and on devices.

#### Add `canvist`, a pure Dart package, and rebuild `canvist_flutter` on it

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #113](https://github.com/canvist/canvist/pull/113)

Add `canvist`, a pure Dart package (`platforms/dart`, no Flutter) over `canvist_headless`, and rebuild `canvist_flutter` on top of it.

- The Rust adapter (`canvist_dart`, formerly `canvist_flutter`) binds `canvist_headless` through flutter_rust_bridge and is compiled by the Dart build hook, so `dart run`, `dart test`, and `dart build cli` work on macOS and Linux with the Dart SDK alone. A small loader finds the library through the Dart VM's native-assets mapping, which flutter_rust_bridge's file-name loader cannot.
- `EngineBuilder.add(Extensions.bold)` returns typed handles, generated from the extension metadata, whose methods return typed `Command`s and `Query<T>`s. Engines, documents, formats, UTF-16 positions, snapshots, `CanvistException` with shared `ErrorCode`s, and the Yjs peer and y-sync server API mirror the Rust and TypeScript packages.
- `dart test` passes the shared conformance fixtures (30 of 30), API tests, and an end-to-end test of the `dart:io` example server (Markdown conversion plus a y-websocket endpoint) with two peers over WebSockets. A new `dart` workflow runs them on Linux and macOS without Flutter.
- `canvist_flutter` now depends on and re-exports `canvist`; its example app and integration tests use the real engine instead of the placeholder handle.
- `Engine::named` registers StarterKit extensions by name, shared by the TypeScript and Dart bindings.

#### Paint ink strokes on iOS, Android, and in Flutter

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #179](https://github.com/canvist/canvist/pull/179)

Display lists now carry ink strokes past the web canvas to the native and Flutter hosts.

- `canvist_ffi` adds `DisplayItem::Stroke` with the stroke's points, width, colour, and bounds. The iOS and Android `DisplayPainter`s draw it as a polyline with round caps and joins.
- `canvist-dart` adds `ViewItemKind.stroke`, with `ViewItem.points` as `x, y` pairs and `ViewItem.lineWidth`. The item's rectangle bounds the points and caps.
- `canvist_flutter`'s `DisplayPainter` draws strokes the same way. A stroke of one point is a dot.

### 🐛 Fixed

- **Stop restarting Android keyboards while the editor has focus.** Android keyboards mark the word at the caret when their input starts, for suggestions. `CanvistEditor` sent its own state back without that mark, which made Android restart the keyboard, which marked the word again, several times a second for as long as the editor had focus. The keyboard and its suggestion strip churned, and suggestions and autocorrect kept resetting. The editor now leaves the word the keyboard marks alone, and composing over it works as before. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #187](https://github.com/canvist/canvist/pull/187)

#### Publish the Dart and Flutter packages to pub.dev

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #150](https://github.com/canvist/canvist/pull/150)

The `canvist` package's Rust crate no longer inherits anything from the Cargo workspace. It names `canvist_headless` by the exact crates.io release it was generated against, which monochange bumps on every release, and the workspace's `[patch.crates-io]` builds the local sources inside this repository. So the build hook compiles the crate from the pub cache, where the workspace does not exist.

Both packages now ship a `LICENSE`, a `README.md`, and a repository link, and allow `flutter_rust_bridge` patch releases. CI validates both archives with `pub publish --dry-run` and builds and tests the `canvist` archive outside the repository. The release workflow publishes them after crates.io.

- **Keep a selection the app sets while the keyboard is still starting.** A keyboard's first updates after the editor gains focus describe the caret the editor opened with. When an app set a new selection in that moment, for example selecting everything as the editor opens, those late updates arrived after it and collapsed the selection, so the next format applied to nothing. `CanvistEditor` now recognises an update that only returns to a selection it has since replaced, and keeps its own. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #195](https://github.com/canvist/canvist/pull/195)

## 0.1.0

- First version: the Flutter binding for canvist, built on the pure Dart `canvist` package.
