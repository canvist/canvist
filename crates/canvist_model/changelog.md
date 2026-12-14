All notable changes to this project will be documented in this file. This changelog is managed by [monochange](https://github.com/monochange/monochange).

## [0.3.1](https://github.com/canvist/canvist/releases/tag/v0.3.1) (2026-12-14)

### 🐛 Fixed

#### Fix base-36 `BlockId` JSON and eliminate core/extension scale traps and WASM leaks

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #319](https://github.com/canvist/canvist/pull/319)

Fixes a `BlockId` base-10 serialization bug in `Document::to_json_string`, eliminates quadratic and full-document scale bottlenecks across `canvist_core` and extensions, and strips accidental `zmij`, `ipnsort`, `driftsort`, and Unicode debug-table leaks from WebAssembly builds.

##### What changed

- **Base-36 `BlockId` serialization fix:** `Document::to_json_string` now writes `BlockId` in base 36 via a stack-buffered formatter shared with `BlockId::Display`, matching `Document::to_json` and `BlockId::from_str`.
- **Core & regex speedups:** `structure::delete_range` now batches contiguous covered sibling ranges per tree level (O(depth + removed) instead of O(N^2)), `commands::marks_at` uses single-pass `InlineText::marks_around`, `is_mark_active` avoids allocation at collapsed carets, and `mini_regex` tracks required-byte multiplicity and a secondary literal byte so input rules reject non-matching trigger characters before spawning the PikeVM.
- **Extension scale fixes:** `Details::after_update` repairs only touched/inserted details blocks instead of scanning all blocks on every structural edit; `MarkdownReveal` checks boundaries without allocating all-runs vectors; `CharacterCount` adds ASCII fast paths and early-exit limit checks; `ClearFormatting` removes only present mark kinds and skips top-level lifts; `FindAndReplace` hoists pattern compilation, adds exact/ASCII fast paths, and binary-searches navigation steps.
- **WASM size & binding cleanups:** `clipboard::html_write` serializes ink strokes via `canvist_model::write_value_json` (removing `serde_json`/`zmij` from `/full`), `display`/`emoji`/`hashtag` use `canvist_model::sort_compact_by` on `wasm32`, `canvist_web` removes `{other:?}` debug formatting, and `canvist_headless_wasm` streams `snapshot()`, serializes `query_value()` directly, and fast-paths empty/`null` arguments.

<details>
<summary><strong>⚡ Performance</strong></summary>

#### Faster document editing, CRDT sync, and streaming Markdown/HTML/JSON exports

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #315](https://github.com/canvist/canvist/pull/315)

Removes allocations and quadratic work from the core editing, CRDT, collaboration, and clipboard export paths.

##### What changed

- **Streaming exports:** Markdown export is about 78% faster, HTML about 49%, and JSON about 24% by streaming directly instead of building intermediate trees.
- **Core & model:** inline `TouchedBlocks`, `blocks_between` range traversal, cached `after_updaters`, `Vec`-backed savepoints, inline capture slots in `mini_regex`, and ASCII fast paths.
- **CRDT & collab:** `Vec`-backed `Value::Map` and `FastProps`, boxed `Value::Transform`, zero-copy snapshot decoding, raw-byte `merge_deltas` splicing, and `O(N)` reconcile skipping unchanged blocks.

#### Stream JSON parsing, eliminate parser allocations, and optimize cloud sync ticks

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #326](https://github.com/canvist/canvist/pull/326)

Adds a zero-AST fast-path streaming ProseMirror JSON reader on native targets with fallback to `Document::from_json`, eliminates per-paragraph and per-token heap allocations across the Markdown and HTML clipboard parsers (including an `O(N^2)` unclosed-quote rescan in the HTML tokenizer), and cuts timer-wheel churn, clean-room tick locking, and post-compaction snapshot re-encodes in `canvist_cloud`.

##### What changed

- **Streaming ProseMirror JSON reader (`canvist_model`, `canvist_headless`):** Added `Document::from_json_str` with a native fast-path parser that streams ProseMirror/Canvist JSON directly from `&str` into `BlockTree` and `InlineText` without intermediate `serde_json::Value` trees or `BTreeMap`s, falling back to `serde_json::from_str` + `Document::from_json` for uncommon constructs, errors, and `wasm32` size constraints (`headless/load_json/100`: `191.1 µs -> 55.3 µs`, 3.5× faster; `headless/load_json/10000`: `56.05 ms -> 6.06 ms`, 9.3× faster).
- **Clipboard Markdown and HTML parsers (`canvist_extension_clipboard`):**
  - Added a single-pass plain-text fast path and bulk plain-run copy in `markdown_inline::parse_inline`, guarded `pipe_table` behind cached schema table support and pipe-byte presence (preserving compile-time `cfg!(feature = "table")` dead-code elimination), cached paragraph metadata on `tree::Builder`, and replaced per-block `fit_one` `Vec` allocations with a pre-sized `fit_into` accumulator (`headless/load_markdown/100`: `121.1 µs -> 43.1 µs`, 2.8× faster; `headless/load_markdown/10000`: `12.86 ms -> 4.67 ms`, 2.8× faster).
  - Borrowed lowercase tag names and entity-free text runs via `Cow<'a, str>` in `html_token`, eliminated `Vec<&str>` / `join(" ")` allocations on single-spaced HTML paragraphs in `html_read`, fixed `O(N^2)` unclosed-quote rescans in `html_token::Tokenizer::tag_end` via lazy DFA memoization (with a proportionality test), and short-circuited empty `style` attributes in `html_role` (`headless/load_html/100`: `114.4 µs -> 48.2 µs`, 2.4× faster; `headless/load_html/10000`: `14.49 ms -> 7.18 ms`, 2.0× faster).
- **Cloud sync service (`canvist_cloud`):**
  - Pinned a single reusable expiry `tokio::time::Sleep` across `hocuspocus::run` loop iterations, switched `Outbox::Frame` to `Bytes`, and short-circuited empty paused-document maps.
  - Added a lock-free `needs_tick` flag on `Room` so `Rooms::tick` skips clean active rooms without cloning `Arc<Room>` or acquiring room mutexes, populated `cached_full_step2` directly from freshly compacted snapshots via `protocol::step2_bytes`, and offloaded large pending update merges in `take_rows_async` to `spawn_blocking`.
- **Benchmarks & tests:** Added `headless/load_html/{100,10000}` benchmarks, streaming JSON fast-path & parity/error tests, HTML unclosed-quote linearity test, and cloud `needs_tick` / compaction cache tests.

</details>

## [0.3.0](https://github.com/canvist/canvist/releases/tag/v0.3.0) (2026-12-09)

### 🐛 Fixed

- **Stop scaling parsed numbers once their result is known.** `parse_finite_f64` scaled its mantissa one 22-digit chunk at a time for the full exponent the text declared, so a declared exponent far beyond what an `f64` can express kept the loop running long after the result could no longer change. The scaling loop now stops as soon as the value becomes infinite (positive exponent) or zero (negative exponent), which it reaches within a small constant number of chunks, so the work of a parse is bounded by its text rather than its exponent. Parsed results are unchanged bit for bit, verified against fixtures captured from the previous behaviour, including signed zeros and values outside the finite range. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #303](https://github.com/canvist/canvist/pull/303)
- **Bound the grid a table's spans can make.** `TableMap::new` sized a table's dense grid from its row and column spans alone, so spans read from imported content could ask for a grid far larger than the table holding them. The grid now shares a fixed budget of slots, the new public `MAX_TABLE_SLOTS`, over the table's rows, and no row grows past its share: a cell crossing the row's last column is cut short there, the way a cell already is by one spanning down into its slot from above, and a cell past it leaves the grid. Tables whose grid fits the budget are built exactly as before, and a table with more rows than the budget still builds a grid one column wide. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #300](https://github.com/canvist/canvist/pull/300)
- **End a video URL's authority where a browser ends it.** `video_kind` now terminates the authority at `\` as well as `/`, `?`, and `#`, matching how browsers parse `http`, `https`, and protocol-relative URLs. It also removes ASCII tabs and newlines from the input first, as the URL standard does, then refuses whitespace or control characters in the URL's authority only (a browser percent-encodes them in the path, the query, and the fragment), as well as hosts containing characters outside ASCII letters, digits, dots, and hyphens. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #302](https://github.com/canvist/canvist/pull/302)

<details>
<summary><strong>⚡ Performance</strong></summary>

#### Reduce latency, WASM bundle sizes, and bytes transferred across the workspace

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #279](https://github.com/canvist/canvist/pull/279)

- **Core, layout, collab, FFI, and scene latency:** eliminated per-keystroke allocations and full-document rescans across `canvist_model`, `canvist_core`, `canvist_layout`, `canvist_collab`, `canvist_ffi`, `canvist_headless`, `canvist_paint`, `canvist_canvas`, `canvist_scene`, and `canvist_desktop` (Fenwick-tree `TextIndex`, incremental wrap and scroll caches, pre-indexed keymaps, fast JSON/HTML/Markdown codecs, and compact PikeVM regex matching).
- **WASM bundle minimization:** replaced `core::fmt` float formatting/parsing tables, drift-sort monomorphizations, `serde_json/std`, and small hash maps across WASM crates with table-free helpers and compact arrays, switched `@canvist/canvas` to `--profile wasm-release` with `--cfg canvist_omit_docs`, and reduced `@canvist/web` WASM from 910 KB raw (356.8 KB gz / 282.7 KB br) to 783.8 KB raw (312.2 KB gz / 246.5 KB br) and the Vite app bundle from 371.0 KB gz to 326.8 KB gz.
- **Website and services:** pinned the Bricolage display font axis (`-23.7 KB` per page), removed the `/playground` boot waterfall (`-47.4%` editor-ready latency), and cut allocation and serialization overhead in `canvist_cloud` and `canvist_dictation_relay`.
- **PR regression gates:** re-enabled `bench / speed` and `bench / bundle size` on pull requests and tightened the WASM bundle budgets in `tools/bench/size.json` and `packages/canvist-web/package.json`.

</details>

## [0.2.2](https://github.com/canvist/canvist/releases/tag/v0.2.2) (2026-11-25)

### 🚀 Feature

#### One crate per extension, combined by canvist_extensions

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #252](https://github.com/canvist/canvist/pull/252)

Each Rust extension is now its own crate under `crates/extensions`, named `canvist_extension_<name>`: `canvist_extension_bold`, `canvist_extension_heading`, `canvist_extension_table`, and so on. An app can depend on exactly the extensions it registers.

`canvist_extensions` keeps every feature and every public path: each feature now enables the matching crate and re-exports its types, so `canvist_extensions::Heading` and `canvist_extension_heading::Heading` are the same type. Nothing changes for code that uses `canvist_extensions` or `canvist::extensions`.

The crates follow TipTap's packages: one per mark and per media type, `canvist_extension_list` for every list type (as `@tiptap/extension-list`), and `canvist_extension_text_style` for the `textStyle` mark and its attributes (as `@tiptap/extension-text-style`).

The helpers the extensions shared are now public, for anyone writing their own:

- `canvist_core::query`: `around`, `attr_around`, `mark_active`, and `shared_mark_attr` read the selection's surroundings by type name.
- `canvist_core::SimpleMark` and `MarkHandle` describe a mark that only switches on and off, such as bold.
- `canvist_model::video_kind` is the policy for which URLs a video block may embed.
- `canvist_extension_media::MediaBlock` describes an atomic block a command inserts, such as an image.
- `canvist_extension_suggestion` finds trigger-character suggestions such as `@ad`, as TipTap's `@tiptap/suggestion` does.

Each extension also has an npm package, `@canvist/extension-<name>`, that re-exports its descriptor from `@canvist/core`, so you can import an extension on its own: `import { table } from "@canvist/extension-table"`. These packages load no WebAssembly.

Dart keeps every extension in one package, `canvist_extensions`, which re-exports the typed descriptors and handles from `canvist`. The engine and existing `Extensions.bold` API remain in `canvist`; no per-extension pub.dev rollout is needed.

### 📝 Changed

#### Write the table spans the grid was built with to HTML

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #267](https://github.com/canvist/canvist/pull/267)

Server-rendered HTML wrote a cell's `colspan` and `rowspan` as the document held them, while the table's grid clamped them. A cell whose JSON claimed a `colspan` of `4294967295` was laid out across 1,000 columns but exported with the full number. The HTML now carries the clamped spans: at most 1,000 columns and 65,534 rows, the limits browsers apply.

`canvist_model` exports those limits as `MAX_COLSPAN` and `MAX_ROWSPAN`, and the table extension and the HTML reader use them in place of their own copies.

### 🐛 Fixed

- **Clamp table colspans to 1,000 columns.** `TableMap` sized a table's grid by every cell's `colspan`, however large. A document whose cell claimed a colspan of `9223372036854775807`, as any JSON can, made layout panic with a capacity overflow, and one of a billion columns tried to allocate gigabytes. A colspan over 1,000 is now clamped to 1,000, as browsers clamp the HTML attribute, so table layout and the table commands see the same grid a browser would. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #262](https://github.com/canvist/canvist/pull/262)

## [0.2.1](https://github.com/canvist/canvist/releases/tag/v0.2.1) (2026-11-07)

### Changed

- **No package-specific changes were recorded; `canvist_model` was updated to 0.2.1 as part of group `sdk`.**

## [0.2.0](https://github.com/canvist/canvist/releases/tag/v0.2.0) (2026-11-04)

### 🚀 Feature

#### Add `canvist_model`, the block-based document model

- `Schema` built from block, mark, and embed specs that extensions contribute.
- `Document` with stable `BlockId`s, nested containers, and `InlineText` that stores formatting as mark runs and embeds as single characters.
- Invertible `Step`s with point mapping. `Transaction` applies them atomically with rollback, and `Commit` records which blocks changed for incremental layout.
- ProseMirror/TipTap-compatible JSON import and export.
- Property tests for invariants and exact undo, a 20,000-keystroke typing stress test, and `divan` benchmarks covering 100 to 100,000 blocks.

#### Add `canvist_core`, the platform-agnostic editing engine

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #90](https://github.com/canvist/canvist/pull/90)

Add `canvist_core`, the platform-agnostic editing engine, and `Transaction::allocate_id` in `canvist_model` so commands can create blocks inside a transaction.

- `EditorState` holds the document, selection, stored marks, and IME composition. Every change goes through `EditorState::change` or `EditorState::apply_steps`, which map the selection and composition, clear stale stored marks, and keep the document non-empty.
- Commands as plain functions: typing with mark inclusivity, deleting by grapheme, word, line, or document (joining blocks and lifting out of containers at block boundaries), marks, select all, block selections, and IME composition.
- Selection motion by grapheme cluster and word (UAX #29), line, and document, treating embeds and atomic blocks as single stops. Vertical motion goes through the `LineNavigator` trait, with a paragraph-based fallback for headless use.
- An outline notation for before/after command tests.

#### Add subscript, superscript, highlight, and TipTap's text style kit

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #155](https://github.com/canvist/canvist/pull/155)

canvist's first extensions beyond TipTap's StarterKit, each behind its own Cargo feature in `canvist_extensions` (`full` enables every one), with TipTap's JSON names, commands, and keys:

- `Subscript` (`Mod-,`) and `Superscript` (`Mod-.`), which exclude each other.
- `Highlight`: `==text==`, `Mod-Shift-h`, and a `color` attribute (multicolour by default; `Highlight { multicolor: false }` matches TipTap's default).
- `TextStyle` with `Color`, `BackgroundColor`, `FontFamily`, `FontSize`, and `LineHeight`, which each add one attribute to the `textStyle` mark, with set and unset commands and a query for the shared value.

Supporting changes:

- `canvist_model`: `SchemaBuilder::block_attrs` and `mark_attrs` add attributes to types other extensions register, like TipTap's global attributes. `MarkSpec::excludes_registered` excludes marks only when the schema has them. `EmbedSpec::attrs` sets an embed's defaults.
- `canvist_core`: `commands::update_mark_attrs` rewrites one mark's attributes run by run, keeping each run's others.
- `canvist_layout`: `TextStyle::baseline_shift` and `TextPatch::baseline_shift` raise or lower text like CSS `vertical-align`, in canvas layout and server-rendered HTML alike. `AttrBinding::LineHeight` reads a mark's line height. The StarterKit theme styles `subscript`, `superscript`, and `textStyle.backgroundColor` and `lineHeight`. `TextStyle` has a new public field, so code that builds one literally must set `baseline_shift`.
- Clipboard formats: HTML reads and writes `<sub>`, `<sup>`, `<mark data-color>`, and `<span style>`; Markdown writes `==text==` and GitHub's `<sub>` and `<sup>` tags and reads them back. Pasted marks keep only the attributes their type declares.
- `canvist_headless`: the `full` feature registers every extension by name in `Engine::named`, which `canvist_headless_wasm` and the Dart bridge enable. The browser editor still compiles the StarterKit only. `Engine::named` now registers names in one fixed order whatever order they are given in, so the same names always build the same schema and every binding nests and serializes marks alike.
- `@canvist/headless/full` and the Dart `canvist` package export a typed descriptor and handle for each new extension, generated from the new full metadata snapshot. `allExtensions` (TypeScript) and `Extensions.starterKit` (Dart) list them; `starterKit` is unchanged.
- Conformance fixtures can list `extensions` to add to the StarterKit, and every runner supports them.

The StarterKit theme's rules for blocks, marks, and embeds beyond the StarterKit sit behind a new `canvist_layout` feature, `theme-extensions`. `canvist_canvas`, `canvist_canvas_wasm`, and `canvist_paint` turn it on. `@canvist/web` builds without it, and its bundle budget moves to 352,000 gzipped bytes for the engine growth every host shares.

- **Share the HTML link URL policy.** Expose is_safe_link_url for browser-facing document serializers, allowing HTTP, HTTPS, mailto, and relative references. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #218](https://github.com/canvist/canvist/pull/218)

#### Add mentions, hashtags, and emoji on a shared suggestion system

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #166](https://github.com/canvist/canvist/pull/166)

Three extensions, each behind its own Cargo feature and part of `full`, share one suggestion engine, like TipTap's Suggestion utility and Remirror's suggesters. Typing `@`, `#`, or `:` after a space starts a suggestion. A `…Suggestion` query reports `{ char, query }`, a command replaces the trigger with the pick and a space, and Escape or a dismiss command hides it until the trigger is typed again.

- `Mention`: TipTap's `mention` embed with `id`, `label`, and `mentionSuggestionChar`, plus `insertMention`, `dismissMentionSuggestion`, and `mentionSuggestion`. Backspace after a mention turns it back into its trigger.
- `Hashtag`: a `hashtag` mark with a `tag`, marked as you type and paste, with `insertHashtag`, `dismissHashtagSuggestion`, `hashtagSuggestion`, and a `hashtags` list query.
- `Emoji`: TipTap's `emoji` embed with `name`, plus canvist's `emoji` attribute holding the character. It covers GitHub's 1,870 gemoji, `:shortcode:` as you type, `setEmoji`, `dismissEmojiSuggestion`, `emojiSuggestion`, and `searchEmoji({ query, limit })`.

Supporting changes:

- `canvist_model`: `Value::Map` holds nested attributes. JSON objects in attributes become maps instead of `null`, and they round-trip.
- `canvist_core`: `ValueType::List` and `ValueType::Record` describe structured query answers. Bindings generate typed lists and records from them.
- `canvist_collab`: maps in attributes travel through Yjs instead of being dropped.
- `canvist_layout`: `EmbedStyle::Label` gains a `fallback` attribute, drawn when the label's attribute is missing: after the prefix, or as `:value:` without one. The StarterKit theme draws an emoji without its character as `:name:` and a mention without a label as `@id`, as every export does. Code that builds a `Label` literally must set `fallback`.
- `canvist_headless`: query and command arguments accept JSON objects.
- Clipboard: HTML reads and writes TipTap's mention and emoji spans and canvist's hashtag spans. A mention without a label reads back without one. Plain text and Markdown write what a mention or emoji shows.
- `@canvist/headless` types list and record answers. The Dart `canvist` package answers with typed records, such as `({String char, String query})`, and its queries take arguments.

The `@canvist/web` bundle budget moves to 356,000 gzipped bytes and its wasm budget to 342,000, for JSON object and list values and list and record argument types, which every host runs.

The StarterKit theme's mention rule moves behind `canvist_layout`'s `theme-extensions` feature, beside the emoji rule, so hosts that compile only the StarterKit, such as `@canvist/web`, carry neither.

The Dart package's Flutter editor views turn on `canvist_layout`'s `theme-extensions` feature, so they style the extensions the package ships.

#### Add tables

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #177](https://github.com/canvist/canvist/pull/177)

`Table` (feature `table`, included in `full`) is TipTap's TableKit. It adds a `table` of `tableRow`s holding `tableCell`s and `tableHeader`s, each cell holding blocks, with TipTap's `colspan`, `rowspan`, and `colwidth` attributes.

- **Commands:**
  - `insertTable`;
  - `addColumnBefore`, `addColumnAfter`, `deleteColumn`;
  - `addRowBefore`, `addRowAfter`, `deleteRow`;
  - `deleteTable`, `mergeCells`, `splitCell`, `mergeOrSplit`;
  - `toggleHeaderRow`, `toggleHeaderColumn`, `toggleHeaderCell`;
  - `setCellAttribute`, `goToNextCell`, `goToPreviousCell`, `fixTables`.
- **Query:** `tableCell` returns where the selection head sits, with its spans and the table's size.
- **Selections:** a selection from one cell to another selects the rectangle of cells between them.
- **Keys:** Tab moves to the next cell and adds a row past the last. Backspace and Delete never join text across a cell's edge, and deleting a selection across cells clears them.
- **Headers:** toggling the header row or column leaves the corner cell to the other one when it is on, as TipTap does, so toggling twice changes nothing.
- **Repairs:** short rows are padded with empty cells after every structural change, including a gap left of a cell that spans down from the row above.

`canvist_model` adds `TableMap`, which places a table's cells on its grid from their spans.

Layout places tables on a grid:

- Columns take their `colwidth`, or an even share of what is left.
- Each row is as tall as its tallest cell, and spanning cells grow their last row.
- Grid lines are drawn as CSS's collapsed borders.
- Hit testing, arrow keys, incremental relayout, and splicing all follow the grid.
- A keystroke in a table of 1,000 cells relays out in about 7 µs.

The HTML renderer writes a fixed-layout `<table>` with the same column widths, and gives header cells a `scope`: `col` across the first row and `row` down the first column. The StarterKit theme draws hairlines and tints header cells.

HTML reads and writes `<table>` as TipTap does, including bare text in cells and a row that a merged cell spans entirely. Markdown writes a GitHub pipe table when the table fits one exactly, and HTML when it does not. It reads both back, with column alignment.

Grid layout sits behind a new default `canvist_layout` feature, `tables`, which `canvist_canvas`, `canvist_canvas_wasm`, and `canvist_paint` turn on. `canvist_web` builds without it, and the `@canvist/web` bundle budget moves to 357,000 gzipped bytes and its wasm budget to 343,000, for the grid hooks every host carries.

#### Add the headless, typed extension API (architecture Decision 8)

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #102](https://github.com/canvist/canvist/pull/102)

- `canvist_model`: `Document::savepoint`, `rollback_to`, and `release`. A rollback restores the content, the version counter, every block revision, and id allocation exactly, so a dry run leaves layout caches warm. Savepoints nest.
- `canvist_core`:
  - `EditorBuilder::add` returns an extension's typed handle, behind `TypedExtension` and an unforgeable `Registration`.
  - `CommandSpec` and `QuerySpec` declare named commands and queries with typed, checked arguments (`Field`, `ValueType`). `Editor::run_named`, `command_named`, and `query` serve dynamic hosts, and `Editor::metadata` and `metadata_json` describe every node, attribute, command, and query for binding generators.
  - `Editor::can` and `EditorState::dry_run` answer whether a command would apply without changing anything. `Editor::chain` runs commands all or nothing as one undo step, and `EditorState::atomic` backs it.
  - `Extension::commands` now returns `CommandSpec`s, and `queries` and `nodes` are new.
  - Input rules run only when the typed character can complete their pattern, and unanchored rules search a bounded `Lookback` (64 bytes by default, or the current word for autolinks). A keystroke at the end of a long line no longer scans 500 bytes per rule.
- `canvist_extensions`: every extension has a typed handle (`HeadingHandle::toggle(HeadingLevel::H2)`, `MarkHandle::is_active`, `LinkHandle::href`, ...), argument-checked commands, queries, and node metadata. `StarterKit::add_all` returns all the handles.

### 🐛 Fixed

- **Move the repository to canvist/canvist.** canvist now lives at [github.com/canvist/canvist](https://github.com/canvist/canvist). Every repository, documentation, and badge link points there, the npm packages declare their repository, homepage, and issue tracker (with support@canvist.dev), and the release workflows run for the `canvist` organisation. The website footer has a Contact link to support@canvist.dev. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #148](https://github.com/canvist/canvist/pull/148)
