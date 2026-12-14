All notable changes to this project will be documented in this file. This changelog is managed by [monochange](https://github.com/monochange/monochange).

## [0.3.1](https://github.com/canvist/canvist/releases/tag/v0.3.1) (2026-12-14)

<details>
<summary><strong>⚡ Performance</strong></summary>

#### Faster document editing, CRDT sync, and streaming Markdown/HTML/JSON exports

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #315](https://github.com/canvist/canvist/pull/315)

Removes allocations and quadratic work from the core editing, CRDT, collaboration, and clipboard export paths.

##### What changed

- **Streaming exports:** Markdown export is about 78% faster, HTML about 49%, and JSON about 24% by streaming directly instead of building intermediate trees.
- **Core & model:** inline `TouchedBlocks`, `blocks_between` range traversal, cached `after_updaters`, `Vec`-backed savepoints, inline capture slots in `mini_regex`, and ASCII fast paths.
- **CRDT & collab:** `Vec`-backed `Value::Map` and `FastProps`, boxed `Value::Transform`, zero-copy snapshot decoding, raw-byte `merge_deltas` splicing, and `O(N)` reconcile skipping unchanged blocks.

#### Fix base-36 `BlockId` JSON and eliminate core/extension scale traps and WASM leaks

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #319](https://github.com/canvist/canvist/pull/319)

Fixes a `BlockId` base-10 serialization bug in `Document::to_json_string`, eliminates quadratic and full-document scale bottlenecks across `canvist_core` and extensions, and strips accidental `zmij`, `ipnsort`, `driftsort`, and Unicode debug-table leaks from WebAssembly builds.

##### What changed

- **Base-36 `BlockId` serialization fix:** `Document::to_json_string` now writes `BlockId` in base 36 via a stack-buffered formatter shared with `BlockId::Display`, matching `Document::to_json` and `BlockId::from_str`.
- **Core & regex speedups:** `structure::delete_range` now batches contiguous covered sibling ranges per tree level (O(depth + removed) instead of O(N^2)), `commands::marks_at` uses single-pass `InlineText::marks_around`, `is_mark_active` avoids allocation at collapsed carets, and `mini_regex` tracks required-byte multiplicity and a secondary literal byte so input rules reject non-matching trigger characters before spawning the PikeVM.
- **Extension scale fixes:** `Details::after_update` repairs only touched/inserted details blocks instead of scanning all blocks on every structural edit; `MarkdownReveal` checks boundaries without allocating all-runs vectors; `CharacterCount` adds ASCII fast paths and early-exit limit checks; `ClearFormatting` removes only present mark kinds and skips top-level lifts; `FindAndReplace` hoists pattern compilation, adds exact/ASCII fast paths, and binary-searches navigation steps.
- **WASM size & binding cleanups:** `clipboard::html_write` serializes ink strokes via `canvist_model::write_value_json` (removing `serde_json`/`zmij` from `/full`), `display`/`emoji`/`hashtag` use `canvist_model::sort_compact_by` on `wasm32`, `canvist_web` removes `{other:?}` debug formatting, and `canvist_headless_wasm` streams `snapshot()`, serializes `query_value()` directly, and fast-paths empty/`null` arguments.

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

- **Keep tokenizing HTML proportional to the document's length.** Tokenizing HTML could slow down far faster than the document grew: the search for a raw-text element's closing tag made a lower-cased copy of everything after the element, and the search for the semicolon of a character reference ran over the whole remaining text before applying its length bound. Both searches now stay within the bounds the parser already allows, so tokenizing takes time and allocations proportional to the document's length, and the tokens it produces are unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #305](https://github.com/canvist/canvist/pull/305)

#### Keep Markdown inline parsing linear on unclosed delimiters and bare URLs

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #293](https://github.com/canvist/canvist/pull/293)

The Markdown reader searched for a construct's closer from every delimiter position, so one paragraph of unclosed delimiters — an unclosed `[`, `_a`, `<sub>`, or a run of backticks — cost time quadratic in the paragraph's length. Pasting such a paragraph kept the reader busy far out of proportion to its size, and the same reader serves the Cloud conversion endpoint.

Each inline scan now remembers what it has already examined, so a region of the paragraph is read once per kind of question and parsing a paragraph costs time proportional to its length, whatever delimiters it holds. Bare URLs take part in the same guarantee: the reader asks the writer's scan of each whitespace-free stretch, so a paragraph of URL starts that yields no URL costs one pass over it as well. What the reader recognises and what it produces is unchanged; the reader's tests now also carry a deterministic work counter that holds the scan work to a small constant factor of the paragraph.

- **Keep writing Markdown proportional to the paragraph's length.** Writing a paragraph to Markdown could slow down far faster than the paragraph grew: the search for where a bare URL ends ran again from every scheme start in the paragraph, and every trailing character dropped recounted the whole URL. The writer now searches each stretch once and counts the parentheses once, so writing takes time proportional to the paragraph's length, and what it recognises as a URL and writes is unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #298](https://github.com/canvist/canvist/pull/298)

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

### 🐛 Fixed

#### Escape only what would read as Markdown syntax

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #249](https://github.com/canvist/canvist/pull/249)

Markdown export no longer backslashes every `_`, `*`, `~`, `` ` ``, `[`, `]` and `\` in text. Each is escaped only where it would otherwise read as syntax, judged with the whole line in view: `snake_case`, `a * b`, `[a note]`, `C:\Users` and the `_` and `~` in a bare URL stay as written, while `*stars*`, `[label](href)` and paired backticks are still escaped. Escaped underscores inside bare URLs used to break those links in GitHub-flavoured renderers.

The Markdown reader now treats bare URLs as text, as GitHub does, so a `_` inside one never starts emphasis, and keeps the hard break that two trailing spaces make at the end of a paragraph line.

- **Keep video settings through HTML.** HTML wrote only a video's source and size, so exporting and reading back a document, or copying and pasting a video, lost a YouTube video's `start` and a Twitch video's `autoplay` and `muted`. The frame now carries `start="30"` as TipTap writes it, and `autoplay` and `muted` as boolean attributes, as `<audio>` does, and the reader takes them back. A video that starts from the beginning writes no `start`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #264](https://github.com/canvist/canvist/pull/264)

<details>
<summary><strong>🔨 Refactor</strong></summary>

#### Write the table spans the grid was built with to HTML

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #267](https://github.com/canvist/canvist/pull/267)

Server-rendered HTML wrote a cell's `colspan` and `rowspan` as the document held them, while the table's grid clamped them. A cell whose JSON claimed a `colspan` of `4294967295` was laid out across 1,000 columns but exported with the full number. The HTML now carries the clamped spans: at most 1,000 columns and 65,534 rows, the limits browsers apply.

`canvist_model` exports those limits as `MAX_COLSPAN` and `MAX_ROWSPAN`, and the table extension and the HTML reader use them in place of their own copies.

</details>
