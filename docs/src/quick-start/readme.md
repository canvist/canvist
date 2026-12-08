# Pick your platform

Use this page to find your platform, see what works there today, and jump to a five-minute quick start.

Every platform runs the same Rust core, so documents, extensions, and commands behave the same everywhere. A document you create in Dart exports byte for byte the same as one created in Rust or TypeScript.

## What's available today

| Platform                         | Package                                                   | Status    | Quick start                          |
| -------------------------------- | --------------------------------------------------------- | --------- | ------------------------------------ |
| Web                              | `@canvist/web`                                            | Available | [Web](./web.md)                      |
| React                            | `@canvist/react`                                          | Available | [React](./react.md)                  |
| Vue                              | `@canvist/vue`                                            | Available | [Vue](./vue.md)                      |
| Design canvas                    | `@canvist/canvas`                                         | Available | [Design canvas](./canvas.md)         |
| Server-side rendering            | `@canvist/ssr`, `canvist` (`ssr` feature)                 | Available | [SSR](./ssr.md)                      |
| iOS                              | `Canvist` Swift package                                   | Available | [iOS](./ios.md)                      |
| Android                          | `canvist-android`                                         | Available | [Android](./android.md)              |
| Flutter                          | `canvist_flutter`                                         | Available | [Flutter](./flutter.md)              |
| React Native                     | `@canvist/react-native`                                   | Preview   | [React Native](./react-native.md)    |
| Lynx                             | `@canvist/lynx`                                           | Preview   | [Lynx](./lynx.md)                    |
| macOS, Windows, Linux            | `canvist_desktop`                                         | Available | [Desktop](./desktop.md)              |
| Server: Node, Deno, Bun, Workers | `@canvist/headless`, `@canvist/collab` (with CRDT collab) | Available | [TypeScript](./server-typescript.md) |
| Server: Dart                     | `canvist`                                                 | Available | [Dart](./server-dart.md)             |
| Server: Rust                     | `canvist`                                                 | Available | [Rust](./server-rust.md)             |

**Available** means the package is on its registry at 0.2.2 and its tests run on every change. **Preview** means the same, with one manual step: React Native and Lynx are on npm and pull the Android editor from Maven Central, but on iOS you build the `Canvist` pod from the repository, because it isn't on CocoaPods yet. Until 1.0, a minor release can change APIs; the [changelog](https://github.com/canvist/canvist/blob/main/changelog.md) says how to migrate, and [Upgrading from 0.2.1](#upgrading-from-021) covers the latest release.

## Which one do I need?

- **You want an editor in a web page:** use [`@canvist/web`](./web.md), or its [React](./react.md) and [Vue](./vue.md) bindings. Render it on your server with [`@canvist/ssr`](./ssr.md), and do other server work with `@canvist/headless`, or `@canvist/collab` for documents your server shares with editors.
- **You're building a React Native app:** use [`@canvist/react-native`](./react-native.md), which shows the native iOS and Android editors as a Fabric component.
- **You want a design canvas, like Figma's:** use [`@canvist/canvas`](./canvas.md).
- **You're building a Flutter app:** use `canvist_flutter`: `CanvistEditor` is the editor, and the same engine runs on your Dart server.
- **You're building an iOS app:** use the [`Canvist` Swift package](./ios.md). `CanvistView` is a native UIKit editor, with `CanvistEditor` for SwiftUI.
- **You're building an Android app:** use [`canvist-android`](./android.md). `CanvistView` is a native editor for Views and Jetpack Compose.
- **You're building a desktop app in Rust:** use [`canvist_desktop`](./desktop.md), a native editor component for any winit app.
- **You're building a Lynx app:** use [`@canvist/lynx`](./lynx.md), the same native editors as a `<canvist-editor>` element.
- **You're processing content on a server:** importing Markdown, cleaning pasted HTML, migrating TipTap JSON, or running a collaboration endpoint. Use the server package for your language.
- **You're an AI coding agent:** read [Integrate canvist with an agent](../agents/readme.md) first.

## Upgrading from 0.2.1

0.2.2 splits `@canvist/headless` into packages you pick from, so a TypeScript project that used its subpaths changes a few imports. Nothing else in the API changed:

- **Documents that collaborate:** import `createEngine` from `@canvist/collab` (or `@canvist/collab/full`) instead of `@canvist/headless`. Its engines are `CollabEngine`s and their documents `CollabDoc`s, with the same methods the old ones had. `SyncReply` and `Validation` come from there too.
- **Server-side rendering and scenes:** `@canvist/headless/ssr` is now `@canvist/ssr`, and `@canvist/headless/scene` is now `@canvist/scene`, with the same exports. Scene JSON types are also in `@canvist/core/scene`.
- **Extensions:** `@canvist/headless/extensions`, `/extras`, and `/native` still work; new code can import them from `@canvist/core`.

Rust code that uses `canvist_extensions` or `canvist::extensions` needs no change: each extension is now its own `canvist_extension_<name>` crate, and `canvist_extensions` re-exports them all. The [0.2.2 release notes](https://github.com/canvist/canvist/blob/v0.2.2/changelog.md#migrating) have the full list.
