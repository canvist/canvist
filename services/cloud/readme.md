<p align="center">
  <a href="https://github.com/canvist/canvist">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/vector/lockup-dark.svg">
      <img width="220" src="https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/vector/lockup.svg" alt="canvist" />
    </picture>
  </a>
</p>

<p align="center">
  <a href="https://github.com/canvist/canvist/blob/main/docs/src/readme.md"><strong>Docs</strong></a> ·
  <a href="https://github.com/canvist/canvist/blob/main/docs/src/reference/contributing.md"><strong>Contributing</strong></a> ·
  <a href="https://github.com/canvist/canvist"><strong>canvist</strong></a>
</p>

<p align="center">
  <a href="https://github.com/canvist/canvist/actions/workflows/ci.yml"><img src="https://github.com/canvist/canvist/actions/workflows/ci.yml/badge.svg?branch=main" alt="ci status" /></a>
  <a href="https://unlicense.org"><img src="https://img.shields.io/badge/license-Unlicense-3B2CF5" alt="Unlicense" /></a>
</p>

# canvist_cloud

The server behind canvist Cloud, and the exact binary self-hosters run. It is not published to crates.io; build it from this repository or run the container image.

- **Sync:** a multi-tenant `canvist-sync` v1 binary relay supporting both single-document direct sockets (`/v1/sync/:doc`) and multiplexed multi-document sockets (`/v1/hocuspocus`), with `O(changed_peers)` presence, read-only sessions, and per-document access from short-lived tokens.
- **Durable:** documents persist to Postgres as `canvist_crdt` binary deltas (`CVDL`) and compact into columnar snapshots (`CVSN`); idle documents leave memory and reload on demand. A graceful shutdown persists everything and tells clients to reconnect.
- **Webhooks:** a debounced, signed `document.updated` webhook per environment.
- **REST:** server-side keys mint client tokens, list, read, write, and delete documents.
- **Admin:** the API behind `canvist.dev/admin`. It signs people in by email, creates Stripe coupons (public codes, or private ones for one project), lists projects, and reports first-party analytics.

Incoming frames are validated under `DecodeLimits::relay_default()` before reaching room state. Updates waiting for missing causal dependencies count toward `CANVIST_MAX_DOCUMENT_BYTES`, including updates buffered inside `CrdtDoc`. A room accepts at most 1,024 distinct submissions while dependencies remain unresolved; identical replays do not use more capacity. Charges are released when all waiting updates integrate. Admission is conservative: partially integrated submissions remain charged until then. Once either limit is reached, further new submissions are refused; disconnecting all peers and waiting for idle eviction allows a fresh sync from each client's local state.

Measured on Apple silicon (`test:perf`): one keystroke reaches the last of 100 connected peers in 0.6 ms; a loaded 50-paragraph document holds about 130 KiB; an idle connection about 17 KiB.

See [the API reference](../../docs/src/cloud/api.md) and [self-hosting](../../docs/src/cloud/self-hosting.md).

```sh
CANVIST_TOKEN_SECRET=$(openssl rand -hex 32) cargo run -p canvist_cloud
```

To try the admin dashboard locally, run the server with an admin address and the dev site's URL, then open `http://localhost:4321/admin` from `deno task dev` in `website/`. The sign-in link is printed in the server log:

```sh
CANVIST_TOKEN_SECRET=$(openssl rand -hex 32) \
CANVIST_ADMIN_EMAILS=you@example.com \
CANVIST_ADMIN_URL=http://localhost:4321/admin \
cargo run -p canvist_cloud
```

The integration tests drive real in-process `canvist_collab::SyncSession` WebSocket clients against the server (no Deno runtime required). Set `CANVIST_TEST_DATABASE_URL` to run them against Postgres instead of memory.
