# canvist app: developer changelog

Deployment, infrastructure, and implementation notes for the website and canvist Cloud. The user-facing changelog lives at `/changelog` on the website.

## 0.1.5 (2026-12-14)

Grouped release for `app`.

### 🚀 Feature

#### Migrate hosted services and website deployment to LeptosKit Cloud

_Packages:_ 🟠 _rust:canvist_cloud_, 🟠 _website_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #313](https://github.com/canvist/canvist/pull/313)

Port `canvist_cloud`, `canvist_dictation_relay`, and the website off Railway Cloud onto LeptosKit Cloud (`leptoskit.workspace.toml`, per-app `leptoskit.toml` and `monosecret.toml` manifests, root `.leptoskitignore`, and GitHub Actions workflows).

- **`canvist_cloud`**: adopt `leptoskit_axum` (`Readiness`, `GracefulShutdown`, `serve_listener_with`, `shutdown_signal`) for `/healthz` and `/readyz` probes and platform drain delays, add rustls Postgres TLS support (`sslrootcert=` / `PGSSLROOTCERT` alongside webpki and system roots) and `LEPTOSKIT_DB_MAX_CONNECTIONS` pool sizing, scope the room flush loop and Stripe usage reporter to the Sync role, block Kubernetes internal DNS names in webhook SSRF checks, and run the container as numeric UID/GID `10001:10001`.
- **`canvist_dictation_relay`**: adopt `leptoskit_axum` (`Readiness`, `GracefulShutdown`, `serve_listener_with`, `shutdown_signal`) exposing both `/healthz` and `/readyz`, and run the container as numeric UID/GID `10001:10001`.
- **`website`**: add `/healthz` and `/readyz` handlers and upstream `Host` forwarding in `Caddyfile`, switch `astro.config.ts` and `website/Dockerfile` from `RAILWAY_PUBLIC_DOMAIN` to `LEPTOSKIT_PUBLIC_ORIGIN`, and run Caddy as numeric UID/GID `10001:10001` with writable `/tmp` XDG paths.
- **CI, scripts, and docs**: replace Railway deployment and variable management in `publish.yml`, `deploy-staging.yml`, `services/cloud/stripe/setup.ts`, and internal/user docs with `lk cloud deploy`, `lk cloud secret set`, and `lk workspace check`.

<details>
<summary><strong>⚡ Performance</strong></summary>

#### Stream JSON parsing, eliminate parser allocations, and optimize cloud sync ticks

_Packages:_ ⚪ _rust:canvist_cloud_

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

#### Faster cloud sync and dictation relay with distroless container images

_Packages:_ ⚪ _rust:canvist_cloud_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #317](https://github.com/canvist/canvist/pull/317)

Removes unnecessary allocations and blocking work from the cloud sync server and dictation relay, and switches both Docker images to distroless bases.

##### What changed

- **Cloud sync:** zero-alloc validate scanner, `Bytes` zero-copy responses, `spawn_blocking` for heavy CRDT work, `RwLock` room state, shared `reqwest` client, lazy converter, typed analytics, and `cc-debian13:nonroot` distroless image.
- **Dictation relay:** shared `webpki-roots` TLS connector, lazy timers, reusable outbox buffer, typed provider wire decoding, and distroless image.
- **Cleanup:** deleted obsolete Yjs load/smoke test scripts and duplicate dev dependencies.

</details>

## 0.1.4 (2026-12-09)

Grouped release for `app`.

### 🚀 Feature

#### Add the admin dashboard, Stripe coupons, and first-party analytics

_Packages:_ 🟠 _rust:canvist_cloud_, 🟠 _website_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #274](https://github.com/canvist/canvist/pull/274)

`canvist.dev/admin` is the admin dashboard. It has analytics, Stripe coupons, and projects.

- **Sign-in by email:** only addresses in `CANVIST_ADMIN_EMAILS` are sent a 15-minute link, through Resend (or the server log on localhost). The link is traded for a week-long `HttpOnly`, `SameSite=Strict` session cookie, signed with a key derived from `CANVIST_TOKEN_SECRET`. No session is stored, and removing an address locks it out. `CANVIST_ADMIN_TOKEN` still works for scripts.
- **Coupons:** `POST /v1/admin/coupons` creates a Stripe coupon and its promotion code.
  - A public code works for anyone at Checkout.
  - A private code is bound to one project's Stripe customer, and is applied to the project's subscription if it already pays.
  - The dashboard has presets for free forever, open source, free trials, small teams, and launch codes.
  - Monthly Checkout now accepts promotion codes.
- **Analytics:** the website sends page views and clicks on `data-capture` elements to `POST /v1/events`. It sends no query strings and stores no addresses; one address is read, in memory, only to rate-limit a client's batches. Bots are dropped, and browsers that ask not to be tracked send nothing. `GET /v1/admin/analytics` reports visitors, sessions, page views, bounce rate, time per session, daily visitors and top lists against the period before. The server records `project created` and `checkout started` itself.
- **Projects:** `GET /v1/admin/projects` lists projects with their plan and this month's usage. The existing admin routes moved into the admin module unchanged.
- **Proxy:** Caddy proxies `/v1/admin` and `/v1/events` to the cloud service at `CANVIST_CLOUD_URL`, so the dashboard's cookie stays first-party. `astro dev` does the same.

#### Replace yrs with native canvist_crdt across document sync and Cloud

_Packages:_ 🟠 _rust:canvist_cloud_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #283](https://github.com/canvist/canvist/pull/283)

Replace `yrs` (`y-crdt`) completely across document collaboration (`canvist_collab`), headless collaboration (`canvist_headless`), desktop collaboration (`canvist_desktop`), and the multi-tenant sync relay (`canvist_cloud`) with the native `#![forbid(unsafe_code)]` `canvist_crdt` engine and `canvist-sync` v1 binary protocol.

- **Lossless concurrent split, move, and formatting:** `SplitMarker` splits preserve concurrent inserts, deletes, and Peritext marks in the split tail block; `MovableTree` moves preserve concurrent typing; Peritext mark undo/redo and inline embed undo/redo anchor accurately across concurrent edits.
- **Native UTF-8 & `O(changed_peers)` presence:** eliminates UTF-8 ↔ UTF-16 offset conversion and replaces JSON awareness re-serialization with binary `WireAnchor` carets that follow across block splits.
- **Hardened relay & zero `yrs` dependency:** `canvist_cloud` validates `CVDL`/`CVSN` frames with `DecodeLimits::relay_default()`, handles causal out-of-order updates natively inside `CrdtDoc`, and removes `yrs` (along with the unmaintained `smallstr` / `RUSTSEC-2026-0215` advisory) from the workspace.
- **Document benchmarks (`yrs 0.28` → `canvist_crdt`):**
  - `encode_keystroke` (100 / 10k / 100k paragraphs): `2.75 µs → 966 ns` (2.85×), `2.73 µs → 924 ns` (2.96×), `3.02 µs → 1.09 µs` (2.77×)
  - `apply_remote_keystroke` (100 / 10k / 100k paragraphs): `3.36 µs → 1.21 µs` (2.77×), `3.77 µs → 1.00 µs` (3.76×), `4.23 µs → 1.10 µs` (3.85×)
  - `initial_load` (10,000 paragraphs): `77.31 ms → 31.23 ms fastest / 40.73 ms median` (1.9×–2.5× faster eager load; 3.33 ms / 23× lazy viewport load in `canvist_crdt`)

###### Migration

Replace `canvist_collab::yrs` and `Framing::YWebsocket` / `Framing::Hocuspocus` with `canvist_crdt` and `Framing::Direct` / `Framing::Multiplexed`:

```rust
use canvist_collab::{Binding, Framing, Presence, SyncSession};

let binding = Binding::with_client_id(schema, 1)?;
let presence = Presence::new(&binding);
let session = SyncSession::new(binding, presence, Framing::Direct);
```

### 🐛 Fixed

- **Keep in-flight persistence from restoring a deleted document.** `DELETE /v1/documents/{*name}` now waits for any in-flight flush or idle eviction on the document's room, marks the room closed while holding its persistence lock through the store deletion, and prevents closed rooms from flushing, persisting, or compacting afterwards. _Packages:_ 🟢 _rust:canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #288](https://github.com/canvist/canvist/pull/288)
- **Do not count unwritten documents opened by read-only sync sessions.** `App::admit` now takes the session's `Scope` and leaves monthly active document usage untouched when a read-only session opens a document name that is not active this month and has no stored state; admission checks the store with a byte-free existence lookup. Upgrading an already-open Hocuspocus document from read-only to write scope now re-runs admission with write scope before upgrading the session. Rooms that have never held content and have no peers are unloaded on the next flush pass instead of waiting out the idle eviction, and reading an unwritten name over REST answers 404. _Packages:_ 🟢 _rust:canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #286](https://github.com/canvist/canvist/pull/286)
- **Let a sync room recover from updates that never integrate.** A sync room no longer refuses edits because of the charges left by other peers' updates that are still waiting for a causal prerequisite. When a room reaches a retention bound, an update that fits the document by itself now drops the waiting queue and its charges and is admitted; only a document that is itself full is refused with `DocumentFull`. Charging is unchanged, so retained bytes stay under the document byte limit as before. Clients resend dropped operations on their next sync exchange. _Packages:_ 🟢 _rust:canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #294](https://github.com/canvist/canvist/pull/294)

#### Harden `canvist_crdt` and `canvist_cloud` for multi-agent swarms and high fanout

_Packages:_ 🟢 _rust:canvist_cloud_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #285](https://github.com/canvist/canvist/pull/285)

- Prune unreferenced ephemeral peer IDs from `PeerTable` and `DenseVersionVector` during `CrdtDoc::compact_epoch()` (re-anchoring purged origins cleanly) and add allocation-free `canvist_crdt::protocol::encoded_presence_size()`.
- Replace `O(N)` scans in `canvist_cloud`'s `AwarenessTable` (`owned_by` / `remove_peer`) with an `O(1)` `by_owner` index and bound greeting awareness snapshots (`2,048` entries / `256 KiB`).
- Raise `Room` `FANOUT_CAPACITY` and `MAX_RETAINED_UPDATES` to `1,024`, share lazy-invalidated `Arc<[u8]>` greeting/snapshot frames zero-copy across concurrent joiners, release the room lock before presence fanout, add `Room::apply_batch` for coalesced multi-agent bursts, and run `compact_gc()` / `compact_epoch()` during compaction.

- **Hash Stripe webhook bodies once per request.** `POST /v1/stripe/webhook` now computes the expected HMAC-SHA256 tag once per request and compares each decoded `v1=` signature against it in constant time, caps the number of `v1=` signatures accepted in a `Stripe-Signature` header to 8, refuses empty hex signature values, and limits the route's request body to one mebibyte. _Packages:_ 🟢 _rust:canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #296](https://github.com/canvist/canvist/pull/296)

#### Bound the work one sync frame can cause

_Packages:_ 🟢 _rust:canvist_cloud_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #277](https://github.com/canvist/canvist/pull/277)

The sync relay answered every y-protocols message packed into one WebSocket frame. A frame of a few hundred bytes could repeat a sync step 1 or an awareness query a hundred times and be answered with the whole document, or everyone's presence, each time.

- **Limits:** a frame is refused when it carries more than 16 messages or when its replies would exceed twice the largest document a room admits.
- **Repeated questions:** a sync step 1 and an awareness query are each answered at most once per frame.
- **Refusal:** a refused frame closes the socket with code 1007 and the reason `malformed message`, the same as a frame that cannot be read. y-websocket and Hocuspocus clients send one message per frame, so they are not affected.

- **Patch Vite past the dev-server module injection advisory.** Vite 8.3.4 is inside the affected range for GHSA-p4f5-76q4-ffq7 (CVE-2026-140097). `@canvist/web` and the web example now resolve Vite 8.4.0. The website lock resolves Vite 8.4.0, with Rolldown 1.3.4, through an npm override of `^8.3.7`. _Packages:_ 🟢 _website_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #278](https://github.com/canvist/canvist/pull/278)

#### Unify gzip-optimal WASM build pipeline and gate unused module exports

_Packages:_ 🟢 _website_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #291](https://github.com/canvist/canvist/pull/291)

- Added shared `tools/wasm/optimize-wasm.ts` running `binaryen@132` `wasm-opt -O3` with inlining disabled (`--*-inline-max-function-size=0`, `--low-memory-unused`, `--zero-filled-memory`, `--converge` on `<2.5 MiB` modules, `--enable-simd` when requested), replacing the package-local script in `@canvist/web`.
- Switched `@canvist/headless`, `@canvist/collab`, `@canvist/ssr`, and `@canvist/scene` to `--profile wasm-web --no-opt` with `RUSTFLAGS="--cfg canvist_omit_docs"` (plus `-C target-feature=+simd128` for `@canvist/scene` so `vello_cpu`/`fearless_simd` emits hardware SIMD128 instead of a 1.2 MiB scalar fallback).
- Gated `WasmEngine` and `WasmDoc` in `canvist_headless_wasm` behind the default `document` feature so `@canvist/ssr` (`--no-default-features --features ssr`) and `@canvist/scene` (`--no-default-features --features scene`) only link the classes they export.
- Replaced `BTreeSet<u32>` in `canvist_layout`'s `visible_spans` with a sorted `Vec<u32>`, eliminating a `BTreeSet<u32>` monomorphization across all layout WASM modules.

<details>
<summary><strong>⚡ Performance</strong></summary>

#### Reduce latency, WASM bundle sizes, and bytes transferred across the workspace

_Packages:_ ⚪ _rust:canvist_cloud_, ⚪ _website_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #279](https://github.com/canvist/canvist/pull/279)

- **Core, layout, collab, FFI, and scene latency:** eliminated per-keystroke allocations and full-document rescans across `canvist_model`, `canvist_core`, `canvist_layout`, `canvist_collab`, `canvist_ffi`, `canvist_headless`, `canvist_paint`, `canvist_canvas`, `canvist_scene`, and `canvist_desktop` (Fenwick-tree `TextIndex`, incremental wrap and scroll caches, pre-indexed keymaps, fast JSON/HTML/Markdown codecs, and compact PikeVM regex matching).
- **WASM bundle minimization:** replaced `core::fmt` float formatting/parsing tables, drift-sort monomorphizations, `serde_json/std`, and small hash maps across WASM crates with table-free helpers and compact arrays, switched `@canvist/canvas` to `--profile wasm-release` with `--cfg canvist_omit_docs`, and reduced `@canvist/web` WASM from 910 KB raw (356.8 KB gz / 282.7 KB br) to 783.8 KB raw (312.2 KB gz / 246.5 KB br) and the Vite app bundle from 371.0 KB gz to 326.8 KB gz.
- **Website and services:** pinned the Bricolage display font axis (`-23.7 KB` per page), removed the `/playground` boot waterfall (`-47.4%` editor-ready latency), and cut allocation and serialization overhead in `canvist_cloud` and `canvist_dictation_relay`.
- **PR regression gates:** re-enabled `bench / speed` and `bench / bundle size` on pull requests and tightened the WASM bundle budgets in `tools/bench/size.json` and `packages/canvist-web/package.json`.

</details>

## 0.1.3 (2026-11-25)

Grouped release for `app`.

### 🐛 Fixed

- **Hocuspocus sockets let go of deleted documents.** Deleting a document left it open on Hocuspocus sockets, held by a room nothing saved. Authenticating the same name again on that socket, as a provider created again for it does, kept editing the deleted room: edits were acknowledged but never stored or shared. The socket now closes the document when it is deleted, so the next authentication joins a new room. _Packages:_ 🟢 _rust:canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #261](https://github.com/canvist/canvist/pull/261)

<details>
<summary><strong>⚡ Performance</strong></summary>

- **Compress Convert and document export responses.** `POST /v1/convert`, `GET /v1/documents`, and `GET /v1/documents/{name}` now answer with Brotli or gzip when the client's `Accept-Encoding` allows it, at level 4. A converted or exported document is HTML, Markdown, or JSON, so it arrives about two thirds smaller: an 18.5 KB Markdown export is 6.3 KB with Brotli, for about a millisecond of server CPU. WebSocket routes are unchanged, and clients that send no `Accept-Encoding` get the same bytes as before. _Packages:_ ⚪ _rust:canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #271](https://github.com/canvist/canvist/pull/271)
- **Ship only the font weights the website uses.** The subset fonts keep only the weight range the site sets: 400 to 800 for Bricolage Grotesque and 400 to 700 for Geist Mono, which drops the variation data for the lighter and heavier weights nobody sees. Every page downloads 6.6 KiB less font (67.2 KiB to 60.6 KiB), about 8% of a docs page. Text renders the same; screenshots at every weight the site uses differ only in antialiasing. _Packages:_ ⚪ _website_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #271](https://github.com/canvist/canvist/pull/271)

#### Serve the website precompressed with Brotli

_Packages:_ ⚪ _website_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #271](https://github.com/canvist/canvist/pull/271)

The website build writes a Brotli (quality 11) and a gzip copy beside every compressible file, and Caddy serves those copies instead of compressing each response with zstd on the fly. Every script, stylesheet, page, and WebAssembly module is about 20% smaller on the wire: the homepage goes from 490 KiB to 394 KiB, and the playground's editor module from 351 KiB to 277 KiB.

`deno task perf:serve` and `deno task perf:pages` measure the bytes, paint timings, blocking time, and editor latency of each page; `docs/internal/web-performance.md` explains them and logs the results.

- **Load the homepage's Rive animation only where it is cheap.** The hero's Wet Caret animation loads Rive (about 300 KB with Brotli) only on a 4G-or-faster connection, without Save-Data, on a device with at least 4 GB of memory. Everywhere else the CSS stroke paints the wordmark at once, and the homepage costs 92 KB instead of 387 KB. Browsers that report nothing about the connection (Safari, Firefox) still get Rive. _Packages:_ ⚪ _website_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #271](https://github.com/canvist/canvist/pull/271)

</details>

## 0.1.2 (2026-11-07)

Grouped release for `app`.

### 🐛 Fixed

- **Remove the unmaintained pin-utils dependency from the HTTP stack.** Update Hyper from 1.8.1 to 1.12.0 within its existing compatible version range. This removes pin-utils, flagged by informational advisory RUSTSEC-2026-0441, without adding a cargo-deny exception. _Packages:_ 🟢 _canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #241](https://github.com/canvist/canvist/pull/241)

## 0.1.1 (2026-11-04)

Grouped release for `app`.

### 🚀 Feature

- **Sell annual Builder and Scale plans self-serve.** `POST /v1/billing/checkout` now takes `"interval": "year"` (monthly stays the default). An annual plan bills its base fee yearly and its overage monthly, which Stripe Checkout cannot create, so the annual Checkout page saves a card and the Stripe webhook creates the subscription in flexible billing mode, anchored to the first of the month. A retried or repeated webhook never creates a second subscription, and `POST /v1/billing/plan` keeps an annual subscription annual when it switches between Builder and Scale. _Packages:_ 🟠 _canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #142](https://github.com/canvist/canvist/pull/142)
- **Bill canvist Cloud through a durable usage outbox, Checkout, and the Customer Portal.** Bill canvist Cloud the way Stripe recommends. Usage is reported through a durable Postgres outbox, so restarts and Stripe outages delay it without losing it, and conversions are now billed on the `canvist_conversion` meter as aggregated counts. Subscriptions start with `POST /v1/billing/checkout`, anchored to the first of the month so Stripe's billing periods match monthly active documents; `POST /v1/billing/plan` switches between Builder and Scale; and `POST /v1/billing/portal` opens the Customer Portal. The webhook now handles checkout and invoice events and applies each subscription's current state, so out-of-order events and old subscriptions cannot change a project's plan, and a failed payment keeps the plan while Stripe retries. The setup script adds product tax codes, tax-exclusive prices, the Customer Portal configuration, and a Stripe Tax readiness check. See `docs/src/cloud/stripe-plan.md`. _Packages:_ 🟠 _canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #122](https://github.com/canvist/canvist/pull/122)
- **Add canvist Convert between ProseMirror JSON, HTML, Markdown, and text.** Add canvist Convert to `canvist_cloud`: `POST /v1/convert` turns documents between ProseMirror JSON, HTML, Markdown, and plain text on `canvist_headless` with the StarterKit, and `GET /v1/documents/{name}?format=…` exports a synced document in any of them. Conversions run on the blocking pool under a size limit, a timeout, and a concurrency bound, and count toward the month's usage. `CANVIST_ROLE=convert` serves only these routes, so Convert scales as its own service from the same image. _Packages:_ 🟠 _canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #118](https://github.com/canvist/canvist/pull/118)

#### Count monthly active documents (MADs) and enforce plans

_Packages:_ 🟠 _canvist_cloud_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #117](https://github.com/canvist/canvist/pull/117)

- A document is active in a month once a sync session opens it or the REST API writes it, counted once per project environment and month in a `usage` table. `GET /v1/usage` reports it against the plan as `ok`, `approaching`, `over`, or `capped`.
- The free plan's cap pauses only sessions on documents new this month: the socket stays open, the client keeps editing locally, documents already active keep syncing, and a paused session syncs on its own after an upgrade. Admissions take a per-project lock, so concurrent sessions cannot overshoot the cap.
- Paid plans warn and never pause. New paid documents send one Stripe Billing Meter event each, test-mode keys only, with deterministic identifiers.

- **Stop echoing carets and batch persistence in canvist Sync.** A client's own caret is no longer echoed back to it, which was a third of a typing client's traffic; quiet sockets get a keepalive instead, so clients never hit their reconnect timeout. Each flush now writes every edited document in one transaction of two statements, so Postgres sees four writes a second however many documents are open: 1,000 edited documents flush in 20 ms, down from 155 ms. Adds a live load test (`services/cloud/tests/js/load.ts`), and the smoke and load tests no longer let same-process clients bypass the relay over `BroadcastChannel`. _Packages:_ 🟠 _canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #129](https://github.com/canvist/canvist/pull/129)
- **Turn Stripe subscription events into project plans.** Close the billing loop with Stripe: `POST /v1/stripe/webhook` verifies Stripe's signature and turns subscription events into project plans, so an upgrade unpauses a full free plan on its own. Add `services/cloud/stripe/setup.ts` (`deno task stripe:setup`), an idempotent, test-mode-only script that creates the Billing Meters, products, prices, and webhook endpoint for the provisional plans, and document billing in `docs/src/cloud/billing.md`. _Packages:_ 🟠 _canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #121](https://github.com/canvist/canvist/pull/121)

#### Add `canvist_cloud`, starting with Sync: a multi-tenant y-sync relay

_Packages:_ 🟠 _canvist_cloud_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #116](https://github.com/canvist/canvist/pull/116)

- Stock `y-websocket` and Hocuspocus clients connect to `/v1/sync/{document}` and `/v1/hocuspocus`, with presence, read-only sessions, and per-document access from short-lived HS256 tokens that API keys mint.
- Documents persist to Postgres as merged Yjs updates, compact into snapshots, and leave memory once idle. Updates that write outside the `blocks` root or put bare values in it are refused.
- Debounced, signed `document.updated` webhooks; REST endpoints to list, read, write, and delete documents; health and readiness probes; and a graceful shutdown that persists every room.
- `canvist_collab::Reorder` is now public, so hosts with a bare yrs document apply out-of-order updates safely.

#### Add the canvist website, deployed to Railway

_Packages:_ 🟠 _website_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #115](https://github.com/canvist/canvist/pull/115)

Add canvist's website in `website/`: an Astro site with the landing page, preview pricing with a monthly-active-document calculator, the Sync, Convert and History service pages, and a `/docs` section that renders `docs/src` with Pagefind search.

- The landing page is a "fan deck" of Paint swatches that fans open as you scroll. The hero's Wet Caret paints the wordmark in Rive (`website/rive/`, generated from the brand masters). The page also has the engine typing live with a keystroke-to-paint readout, one document morphing across seven hosts, simulated multiplayer carets, a TypeScript error that lights up when an extension is missing, and benchmark bars read from the architecture doc's budget table at build time.
- Every animation has a reduced-motion state, and GSAP, Rive and the wasm engine never load under reduced motion.
- The site deploys to Railway as the `website` service, built from `website/Dockerfile` at the repository root and served by Caddy.
- A new `website` CI workflow runs the type check, unit tests, the build, Playwright (navigation, reduced motion, responsiveness at 320, 768, 1280 and 1920 px, and axe accessibility checks) and Lighthouse CI. A macOS job compares visual snapshots.

- **Add the /changelog page for app releases.** `/changelog` renders the `changelog` collection (the user release stream monochange writes into `website/src/content/changelog/`), newest version first, with a linkable heading per release and an empty state until the first app release. The footer links to it, and the page joins the end-to-end sweeps (navigation, responsiveness and accessibility in both themes). _Packages:_ 🟠 _website_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #127](https://github.com/canvist/canvist/pull/127)

#### Type in previews, edit every extension in the playground, and see collaborators' cursors

_Packages:_ 🟠 _website_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #235](https://github.com/canvist/canvist/pull/235)

- A docs sample's preview is the editor itself, and people can type in it: the HTML, JSON, and Markdown tabs follow their edits until the code runs again. Documents with extensions beyond the StarterKit load `@canvist/web/full`, so every sample gets an editor.
- In the playground, the Every extension document is an editor with all 49 extensions, and switching on an extension beyond the StarterKit in the Editor example moves its import to `@canvist/web/full` instead of being unavailable.
- The Collaboration example shows each peer's caret, with a name tag in the peer's colour, in every other peer's editor. Its server relays presence over a second socket, and each peer frame learns its name and colour from its URL.
- "Add a peer" only shows for examples with a server, since peers without one share nothing, and a new peer scrolls into view.

#### Embed the web editor on the landing page

_Packages:_ 🟠 _website_

The "Type into the real engine" demo now runs `@canvist/web`, the editor canvist ships.

- The page arrives with the demo's document as HTML, rendered at build time by `@canvist/headless/ssr` with the page's own Bricolage and Geist Mono faces. The editor hydrates from it and swaps in the canvas in one frame, with no layout shift. Visitors without JavaScript, and crawlers, see the text.
- The editor still loads only once the section is on screen and scrolling has settled. Under reduced motion or Save-Data it loads when the visitor presses the document or the button. Starting it leaves focus and the scroll position where they were.
- The sheet follows the site's light and dark themes, and the theme toggle recreates the editor in the other scheme, keeping the document, selection, and focus.
- The readout's values have room for "123.4 ms", so new numbers no longer move the labels.
- The website build compiles `@canvist/headless` and `@canvist/web` from the workspace, in a `packages` CI job and a Rust stage in `website/Dockerfile`.

#### Run the docs' samples on the page, and add a playground

_Packages:_ 🟠 _website_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #234](https://github.com/canvist/canvist/pull/234)

- Every runnable TypeScript sample in the docs, and the browser samples marked `live` (`ts no_run live`), gets a **Run** button. It turns the sample into an editor that reruns as it changes, shows what it printed (and whether that matches the comments `docs/check-snippets.ts` checks), and previews the document it made: painted by `@canvist/web` when it only uses the StarterKit, and as HTML, JSON, and Markdown.
- `/playground` runs examples with server code and browser code: the editor with a toolbar built from its extensions, a document using all 49 extensions, a collaboration server with live peers, and a `node:http` server. A switch for every extension rewrites the code's extension list and import.
- The sandbox (`website/src/sandbox`) runs server code in a worker with `@canvist/headless` (and `/full`, `/ssr`), `ws`, `node:http`, `node:events`, `Deno.serve`, `process`, and `Buffer`, on a `localhost` that only the tab can reach. Browser code runs in frames whose `WebSocket` and `fetch` to `localhost` reach that worker. Code only comes from the page itself, never a URL.
- Agents script the playground through `window.canvistPlayground`, documented in the agents guide.

#### Redesign the landing page for clarity and smooth motion

_Packages:_ 🟠 _website_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #126](https://github.com/canvist/canvist/pull/126)

- The landing page has six beats with one idea each: the hero, the live editor, one document on every platform, writing together, free forever plus the services, and the call to action. Benchmarks, the platform matrix and API samples now live in the docs.
- Motion is CSS transitions on `transform` and `opacity` only, with one easing. Nothing is pinned or scroll-linked, and GSAP is gone. Scrolling stays inside one 60 Hz frame with no long tasks, even with the CPU throttled 4×.
- Nothing is cut off at any common screen size. A new Playwright check scrolls every page across nine viewports and fails on clipped content or horizontal overflow. Visual snapshots cover each viewport's first screen.
- The live editor no longer steals keyboard focus when it loads, and starts only while its section is on screen and scrolling has paused.

### 📝 Changed

- **Move the repository to canvist/canvist.** canvist now lives at [github.com/canvist/canvist](https://github.com/canvist/canvist). Every repository, documentation, and badge link points there, the npm packages declare their repository, homepage, and issue tracker (with support@canvist.dev), and the release workflows run for the `canvist` organisation. The website footer has a Contact link to support@canvist.dev. _Packages:_ 🟢 _canvist_cloud_, 🟠 _website_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #148](https://github.com/canvist/canvist/pull/148)
- **Show every package readme in the docs, without its GitHub header.** The docs' Packages section now includes `@canvist/web`, `@canvist/react`, `@canvist/vue`, `@canvist/headless`, and `@canvist/canvas`, whose lowercase `readme.md` files the loader used to miss on case-sensitive file systems. Readmes open with a centred logo, links, and badges for GitHub and the registries; the site drops that whole header, since its own page header already carries the logo. _Packages:_ 🟠 _website_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #147](https://github.com/canvist/canvist/pull/147)
- **Run Lighthouse on mobile too and report scores in CI.** The website's CI runs Lighthouse with both the desktop preset and the mobile profile, and writes a median-per-page score table to every run's summary. Desktop must reach 95+ in every category, LCP under 1.5 s and CLS 0. Mobile must reach the same scores and CLS 0, and reports LCP over 1.5 s as a warning. The docs search hint no longer shifts layout. _Packages:_ 🟠 _website_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #124](https://github.com/canvist/canvist/pull/124)

### 🐛 Fixed

- **Bound conversion admission before reading input.** Reserve conversion capacity before reading JSON request bodies or loading stored documents for export. When every slot is occupied, return `503` with code `converter_unavailable` immediately instead of retaining inputs in an unbounded semaphore queue. Cancelled uploads and rejected inputs release their slots, while timed-out blocking work retains capacity until it finishes. _Packages:_ 🟢 _canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #223](https://github.com/canvist/canvist/pull/223)
- **Deploy canvist Cloud on Railway as the sync and convert services.** Deploy canvist Cloud on Railway: a multi-stage Dockerfile (`services/cloud/Dockerfile`) producing a Debian slim image with only the `canvist-cloud` binary, run as the `sync` and `convert` services of the `canvist` project in `production` and `staging`. Add a live smoke test (`services/cloud/tests/js/smoke.ts`) that syncs real Yjs clients through a deployment, and document the deployment, its variables, and its measured cost per thousand monthly active documents. _Packages:_ 🟢 _canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #119](https://github.com/canvist/canvist/pull/119)
- **Bound updates waiting for missing dependencies.** Count retained Yjs submissions toward the document byte limit, including updates pending inside yrs, and cap unresolved batches at 128 distinct submissions per room. Identical replays are deduplicated before decoding and readiness scans. Release the retained-input charges when dependencies resolve and both buffers drain. _Packages:_ 🟢 _canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #226](https://github.com/canvist/canvist/pull/226)
- **Prevent webhook DNS resolution from reaching private networks.** Check DNS answers when configuring webhooks and on every new delivery connection. Reject private or mixed address sets, keep the checked addresses for the connection, and disable proxy and redirect bypasses. Stored webhook URLs are rechecked before delivery. Self-hosters can still explicitly enable private destinations. _Packages:_ 🟢 _canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #221](https://github.com/canvist/canvist/pull/221)

#### Fix three ways collaborating peers' documents could diverge

_Packages:_ 🟢 _canvist_cloud_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #135](https://github.com/canvist/canvist/pull/135)

- A block copy that loses its id to a concurrently moved copy is now evicted from where it sits in the shared array, not from its old place in the model. Blocks inserted after it in the same update used to land out of order on the receiving peer.
- A hidden copy of a block, such as one inside a list that no longer allows it, no longer claims the block's id when reading a document from scratch. `Binding::document` used to hide the shown copy and delete it from the shared document.
- `Reorder::take_ready` is replaced by `Reorder::take_next`, which releases one update at a time against the document's current state vector. An update that yrs keeps pending, because it is inserted next to another client's item that has not arrived, no longer lets that client's later updates overtake it. The binding and canvist Sync rooms both apply updates this way.

- **Update rustls-webpki to 0.103.16.** canvist Cloud verifies TLS certificates with rustls-webpki, which 0.103.16 patches for RUSTSEC-2026-0382. _Packages:_ 🟢 _canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #158](https://github.com/canvist/canvist/pull/158)
- **Enforce sync token expiry throughout a connection.** Close live and paused sync connections when their client tokens expire. Validate every Hocuspocus token refresh and replace its scope and lifetime, closing expired sockets with code 1008. _Packages:_ 🟢 _canvist_cloud_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #225](https://github.com/canvist/canvist/pull/225)
- **The image build relinks after copying the site in.** Follow-up to the release pull request workspace builds: the image's deno stage installed from a relinked manifest and then copied the checked-in website over it, restoring dependency ranges that npm cannot resolve yet on a release commit. The relink now runs again after the copy. _Packages:_ 🟢 _website_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #228](https://github.com/canvist/canvist/pull/228)
- **Release pull requests build the site from workspace packages.** Release preparation rewrites internal dependencies to ranges (`^0.2.0`) that name versions npm will only have after the release publishes. A relink step now runs before every website and bundle-size deno resolution — including the website image build — repointing those ranges at the workspace packages, so release pull requests pass CI and the site keeps building from local artifacts. _Packages:_ 🟢 _website_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #227](https://github.com/canvist/canvist/pull/227)
- **Show iOS, Android, and Flutter as available on the landing page.** The landing page's platform list now marks iOS (UIKit and SwiftUI), Android (Views and Jetpack Compose), and Flutter as available, matching the docs, and says "coming soon" for React Native and Lynx instead of internal milestone codes. _Packages:_ 🟢 _website_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #197](https://github.com/canvist/canvist/pull/197)

<details>
<summary><strong>📖 Documentation</strong></summary>

#### Rewrite the docs for people and agents using canvist

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #130](https://github.com/canvist/canvist/pull/130)

- New structure: get started (one quick start per platform, each marked available, preview, or coming soon), core concepts, an extension catalogue, a build-your-own-editor guide, guides, an AI agent guide, canvist Cloud, and reference.
- Every Rust, TypeScript, and Dart sample runs in CI: Rust pages are doc tests of `canvist_book`, and `docs/check-snippets.ts` type-checks, analyzes, and runs the others, checking printed output against the comments.
- The website serves `/llms.txt` and `/llms-full.txt`, and groups the docs sidebar by `SUMMARY.md` parts. A draft `canvist` agent skill lives in `skills/canvist/`.
- Design records, research, the roadmap, and canvist Cloud operations move to `docs/internal/`, outside the published docs.

- **Order the integrations by ecosystem popularity.** The docs sidebar, the platform tables, the agent guide, and `/llms.txt` now list integrations by expected usage: the TypeScript ecosystem first (React, React Native, Vue, web, server-side rendering, the TypeScript server, and the design canvas), then Flutter with the Dart server, iOS, Android, desktop with the Rust server, and Lynx last. _Packages:_ ⚪ _website_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #209](https://github.com/canvist/canvist/pull/209)

#### Document React Native and Lynx, and list them as previews

_Packages:_ ⚪ _website_

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #199](https://github.com/canvist/canvist/pull/199)

- New quick starts for [React Native](docs/src/quick-start/react-native.md) and [Lynx](docs/src/quick-start/lynx.md): install from the repository, show an editor, add a toolbar that follows the selection, save and load, and what calls from JavaScript cost.
- The platform tables in the README and the quick-start index, the website's platforms section, and the agent notes in `/llms.txt` list React Native and Lynx as previews, installed from GitHub.
- The agent guide and the `canvist` skill list React Native and Lynx, and the skill the iOS, Android, and desktop editors, among the packages that exist.

- **Mark the browser platforms Available.** The web, React, Vue, server-side rendering, and design canvas quick starts, the platform tables in the readme and the docs, the agent guide and skill, and the website's platform list now say "Available". The package readmes describe read-only editors, placeholders, menus, collaboration, server rendering, and the bundle budget. _Packages:_ ⚪ _website_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #173](https://github.com/canvist/canvist/pull/173)
- **List the desktop editor as available on the site and in llms.txt.** The platforms section shows Desktop as available on macOS, Windows, and Linux, and the agent notes in `/llms.txt` name `canvist_desktop` among the packages that work today. _Packages:_ ⚪ _website_ _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #163](https://github.com/canvist/canvist/pull/163)

</details>
