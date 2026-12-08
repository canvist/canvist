# API docs and changelog

Use this page to find the full API reference for each package, and to see what changed in each release.

## API reference

Every public type, function, and command is documented in its package, and the registries host those docs. To read them offline, generate them from a clone of the repository:

| Package              | Language   | Hosted docs                                                      | Offline                                               |
| -------------------- | ---------- | ---------------------------------------------------------------- | ----------------------------------------------------- |
| `canvist`            | Rust       | [docs.rs/canvist](https://docs.rs/canvist)                       | `cargo doc -p canvist --all-features --open`          |
| `canvist_headless`   | Rust       | [docs.rs/canvist_headless](https://docs.rs/canvist_headless)     | `cargo doc -p canvist_headless --all-features --open` |
| `canvist_extensions` | Rust       | [docs.rs/canvist_extensions](https://docs.rs/canvist_extensions) | `cargo doc -p canvist_extensions --open`              |
| `canvist_core`       | Rust       | [docs.rs/canvist_core](https://docs.rs/canvist_core)             | `cargo doc -p canvist_core --open`                    |
| `canvist_layout`     | Rust       | [docs.rs/canvist_layout](https://docs.rs/canvist_layout)         | `cargo doc -p canvist_layout --open`                  |
| `canvist_desktop`    | Rust       | [docs.rs/canvist_desktop](https://docs.rs/canvist_desktop)       | `cargo doc -p canvist_desktop --open`                 |
| `@canvist/core`      | TypeScript | [npm](https://www.npmjs.com/package/@canvist/core)               | `deno doc packages/canvist-core/src/mod.ts`           |
| `@canvist/headless`  | TypeScript | [npm](https://www.npmjs.com/package/@canvist/headless)           | `deno doc packages/canvist-headless/src/mod.ts`       |
| `@canvist/collab`    | TypeScript | [npm](https://www.npmjs.com/package/@canvist/collab)             | `deno doc packages/canvist-collab/src/mod.ts`         |
| `@canvist/ssr`       | TypeScript | [npm](https://www.npmjs.com/package/@canvist/ssr)                | `deno doc packages/canvist-ssr/src/mod.ts`            |
| `@canvist/scene`     | TypeScript | [npm](https://www.npmjs.com/package/@canvist/scene)              | `deno doc packages/canvist-scene/src/mod.ts`          |
| `canvist`            | Dart       | [pub.dev/packages/canvist](https://pub.dev/packages/canvist)     | `dart doc platforms/dart`                             |

Each Rust extension also has its own crate and docs, such as [docs.rs/canvist_extension_table](https://docs.rs/canvist_extension_table); `canvist_extensions` re-exports them all.

Each extension's commands and queries are also listed, with their arguments, in the [extension catalogue](../extensions/readme.md). The browser packages' options and methods are on one page: [Browser API](./web-api.md).

## Changelog

- **[The changelog](/changelog)** on the website lists the changes that affect you, in plain language.
- **[GitHub releases](https://github.com/canvist/canvist/releases)** list every package's changes in each release, and [`changelog.md`](https://github.com/canvist/canvist/blob/main/changelog.md) collects them in one file.
