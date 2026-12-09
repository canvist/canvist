<p align="center">
  <a href="https://github.com/canvist/canvist">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/vector/lockup-dark.svg">
      <img width="220" src="https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/vector/lockup.svg" alt="canvist" />
    </picture>
  </a>
</p>

<p align="center">
  <a href="https://github.com/canvist/canvist/blob/main/docs/src/quick-start/server-rust.md"><strong>Quick start</strong></a> ·
  <a href="https://docs.rs/canvist_collab"><strong>API</strong></a> ·
  <a href="https://github.com/canvist/canvist/blob/main/docs/src/readme.md"><strong>Docs</strong></a> ·
  <a href="https://github.com/canvist/canvist/blob/main/docs/src/reference/contributing.md"><strong>Contributing</strong></a> ·
  <a href="https://github.com/canvist/canvist"><strong>canvist</strong></a>
</p>

<p align="center">
  <a href="https://crates.io/crates/canvist_collab"><img src="https://img.shields.io/crates/v/canvist_collab?color=3B2CF5" alt="crates.io version" /></a>
  <a href="https://docs.rs/canvist_collab"><img src="https://img.shields.io/docsrs/canvist_collab" alt="docs.rs status" /></a>
  <a href="https://github.com/canvist/canvist/actions/workflows/ci.yml"><img src="https://github.com/canvist/canvist/actions/workflows/ci.yml/badge.svg?branch=main" alt="ci status" /></a>
  <a href="https://unlicense.org"><img src="https://img.shields.io/badge/license-Unlicense-3B2CF5" alt="Unlicense" /></a>
</p>

# canvist_collab

Real-time collaboration for [canvist](https://github.com/canvist/canvist) documents and canvas scenes powered by [`canvist_crdt`](../canvist_crdt) (`#![forbid(unsafe_code)]`).

Most apps add it through [`canvist`](../canvist), the crate to install, as `canvist::collab` and `canvist::crdt` behind the `collab` feature: `cargo add canvist --features collab`.

> **Release status:** this page describes `main`. `canvist_collab` 0.2.2 on crates.io still syncs through `yrs` (Yjs); native `canvist_crdt` sync ships in the next release ([which release has native sync](../../docs/src/guides/collaboration.md#which-release-has-native-sync)).

- **Direct step mirroring:** mirrors `canvist_model::Document` and `canvist_scene::Scene` directly into `canvist_crdt::CrdtDoc` and back in native UTF-8 byte offsets without diffing or UTF-16 translation.
- **Lossless splits & atomic moves:** Notion-style `SplitMarker` splits preserve concurrent typing, deletions, and Peritext marks in the split tail block; Kleppmann `MovableTree` moves eliminate duplicate/evicted blocks and preserve concurrent typing inside moved blocks.
- **Robust & hardened:** updates may arrive out of order or twice (handled natively by `CrdtDoc` causal buffering), wire frames enforce `DecodeLimits`, and blocks that break the schema are hidden rather than deleted.
- **Shared undo with O(1) drag coalescing:** `Track::Step` / `Track::Merge` compensating undo reverts only local edits and collapses 100,000-frame canvas drags into a single O(1) undo step with zero snapshot leak.
- **Sync and scalable presence:** transport-agnostic `canvist-sync` v1 binary sessions (`Framing::Direct` and `Framing::Multiplexed`), and `O(changed_peers)` binary `WireAnchor` presence carets that follow across block splits.

Mirroring a keystroke into a binary CRDT delta takes under 1 µs (~924–1,090 ns) and applying a remote keystroke ~1.0–1.2 µs across 100 to 100,000 blocks (2.8–3.9× faster than `yrs 0.28`); remote canvas drag frames apply in ~500–700 ns (11–16× faster). Run `cargo bench -p canvist_collab` to reproduce.

Shared block trees are limited to 64 levels, counting root blocks as level 1. An update that exceeds this limit returns `CollabError::BlockDepthLimit` before changing the model. The CRDT retains the update; once a peer corrects its nesting, the binding rebuilds the model from the bounded shared state.
