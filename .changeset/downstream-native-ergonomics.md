---
"rust:canvist": feat
"rust:canvist_crdt": fix
"rust:canvist_headless": feat
"rust:canvist_ffi": feat
"rust:canvist_headless_wasm": feat
"rust:canvist_web": fix
"@canvist/core": feat
"@canvist/collab": feat
"@canvist/web": fix
"@canvist/scene": feat
"dart:canvist": feat
"canvist_flutter": feat
---

# Native CRDT ergonomics across Rust, WASM, TypeScript, Dart, Flutter, and UniFFI

Expose uniform, idiomatic native CRDT APIs across every downstream language binding after migrating off `yrs`:

- **Rust (`canvist`, `canvist_headless`, `canvist_ffi`):** re-export `canvist::crdt` behind the `collab` feature, add `SceneEngine::from_state` matching `Engine::from_state`, and update UniFFI (`canvist_ffi`) Swift/Kotlin bindings and docs for `canvist_crdt` and `canvist-sync` v1.
- **WASM & TypeScript (`@canvist/collab`, `@canvist/scene`, `@canvist/web`, `@canvist/core`):** add `fromState`, `joinMessage`, and `joinSync` on `CollabEngine`, add `fromState` on `SceneEngine` (keeping `fromYjs` as a deprecated alias), fix `@canvist/web`'s `randomClientId()` to guarantee non-zero `PeerId`s, and drop `yjs` / `y-protocols` / `y-websocket` / `lib0` devDependencies and test harnesses.
- **Dart & Flutter (`dart:canvist`, `canvist_flutter`):** add `Engine.fromState`, `Engine.joinMessage()`, and `Engine.joinSync()` matching Rust and TypeScript ergonomics, keeping `fromYjs` as a `@Deprecated` alias.
- **WASM32 cleanup (`canvist_crdt`):** box `RemovedInline::Embed`'s `Value` payload to shrink the enum and eliminate `variant-size-differences` on `wasm32-unknown-unknown`.
