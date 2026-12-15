# canvist on LeptosKit Cloud

The workspace targets [LeptosKit Cloud](https://cloud.leptoskit.dev) under the `ifiok` organization as three independently deployed projects composed in [`leptoskit.workspace.toml`](../../../leptoskit.workspace.toml), each with `staging` and `production` environments:

| Workspace app | Directory            | LeptosKit Cloud project | Processes                                            | Production domains               |
| ------------- | -------------------- | ----------------------- | ---------------------------------------------------- | -------------------------------- |
| `cloud`       | `services/cloud`     | `canvist-cloud`         | `app` (`sync`, 1 replica) + `convert` (1–4 replicas) | `cloud.canvist.dev`              |
| `dictation`   | `services/dictation` | `canvist-dictation`     | `app` (`canvist-dictation`, 1–4 replicas)            | `dictation.canvist.dev`          |
| `website`     | `website`            | `canvist-website`       | `app` (Caddy serving static Astro output, 1–3)       | `canvist.dev`, `www.canvist.dev` |

Validate the entire workspace manifest and check for project or custom-domain collisions across apps before deploying:

```sh
lk workspace check
lk workspace explain
```

## Architecture & process topology

### `canvist-cloud` (`services/cloud/leptoskit.toml`)

- **Shared image, split roles:** Both `app` (Sync) and `[services.convert]` (Convert) build from the single multi-stage image at `services/cloud/Dockerfile` with build context `../..` (the repository root). Root `.leptoskitignore` trims non-cloud platform trees, build outputs, and signing/keystore files from uploaded source archives.
- **Routing:** `app` answers `/` (including `/v1/sync`, `/v1/hocuspocus`, `/v1/tokens`, `/v1/documents`, `/v1/webhook`, `/v1/usage`, `/v1/events`, `/v1/stripe/webhook`, `/v1/billing/*`, and `/v1/admin/*`). `[services.convert]` declares `public = true` and `routes = ["/v1/convert"]` so LeptosKit Cloud's ingress routes document conversion traffic straight to the horizontally scaled Convert replicas on the same origin.
- **Role scoping:** Set `CANVIST_ROLE=sync` as an environment variable (`lk cloud var set CANVIST_ROLE sync`). `[services.convert.env]` overrides `CANVIST_ROLE = "convert"` on the companion service. Only the Sync role starts the room flush loop and Stripe usage reporter, so environment-wide secrets do not spawn duplicate reporters on Convert replicas.
- **Single-replica Sync:** `app` runs `min = 1, max = 1` in production because active Yjs rooms stay in process memory until cross-instance fan-out exists. Scale vertically (`size = "m"` → `"l"` → `"xl"`) rather than adding replicas.
- **Managed Postgres with TLS and pool caps:** `[db] dialect = "postgres"` provisions a managed Postgres database (`[cloud.database] size = "shared", backups = "daily"`), and `[services.convert]` sets `share_database = true` and `pool = 4` so both Sync and Convert share one `DATABASE_URL` secret while respecting the cluster's connection budget via `LEPTOSKIT_DB_MAX_CONNECTIONS`. `PgStore` uses `tokio-postgres-rustls` whenever `sslmode` is not `disable`, trusting webpki roots, system roots, and any private CloudNativePG CA passed through `PGSSLROOTCERT` or `sslrootcert=`.
- **Health probes & graceful shutdown:** Built on `leptoskit_axum` (`Readiness`, `GracefulShutdown`, `serve_listener_with`, `shutdown_signal`). `/healthz` returns `200 ok` with `Cache-Control: no-store`. `/readyz` returns `200 {"ready":true,"failing":[]}` when ready and `503 {"ready":false,"failing":[...]}` when shutting down or when Postgres cannot be reached. On `SIGTERM`, readiness fails immediately for `GracefulShutdown::DEFAULT_DRAIN_DELAY` (5 seconds) so ingress stops routing traffic before WebSockets close with `1012`, rooms flush and compact, and queued webhooks/Stripe usage drain.

### `canvist-dictation` (`services/dictation/leptoskit.toml`)

- Builds from `services/dictation/Dockerfile` with context `../..`.
- Exposes `GET /v1/dictation`, `GET /healthz`, and `GET /readyz` via `leptoskit_axum::Readiness` and `serve_listener_with`.
- Stateless WebSocket relay; scales horizontally (`min = 1, max = 4` in production; sleeps when idle in staging).

### `canvist-website` (`website/leptoskit.toml`)

- Builds the Astro site and workspace Wasm packages from `website/Dockerfile` with context `..`.
- Runs Caddy as numeric UID/GID `10001:10001` with `XDG_CONFIG_HOME=/tmp/caddy/config` and `XDG_DATA_HOME=/tmp/caddy/data` to satisfy Kubernetes PodSecurity (`runAsNonRoot: true`, `readOnlyRootFilesystem: true`).
- Answers `/healthz` and `/readyz` with `Cache-Control: no-store`.
- Reverse-proxies `/v1/events`, `/v1/admin`, and `/v1/admin/*` to `CANVIST_CLOUD_URL` (e.g. `https://cloud.canvist.dev` in production or `https://staging-canvist-cloud-ifiok.apps.leptoskit.dev` in staging), rewriting `Host` to `{upstream_hostport}` and forwarding `X-Forwarded-For` from trusted cluster/edge proxy ranges so admin cookies remain first-party on `canvist.dev`.

## First-time provisioning & secrets

Secrets live only in LeptosKit Cloud (sealed per environment) or in local Monosecret providers (`services/cloud/monosecret.toml`, `services/dictation/monosecret.toml`) — never in the repository.

1. **Check the organization and provision missing projects.** Project creation includes production. Create staging separately for each new project. Check the plan supports three projects and the production domains before proceeding.

   ```sh
   lk cloud login
   lk cloud project list --org ifiok

   # For each missing project, substitute its slug from the table above.
   project=canvist-cloud
   lk cloud project create "$project" --org ifiok
   lk cloud env create staging --org ifiok --project "$project"
   ```

2. **Set variables and secrets for `canvist-cloud`** (repeat with `-e production`):

   ```sh
   cd services/cloud
   lk cloud var set CANVIST_ROLE sync -e staging
   lk cloud var set CANVIST_ADMIN_EMAILS "owner@canvist.dev" -e staging
   lk cloud var set CANVIST_ADMIN_URL "https://staging-canvist-website-ifiok.apps.leptoskit.dev/admin" -e staging
   lk cloud var set CANVIST_MAIL_FROM "canvist <admin@canvist.dev>" -e staging

   openssl rand -hex 32 | lk cloud secret set CANVIST_TOKEN_SECRET -e staging
   openssl rand -hex 32 | lk cloud secret set CANVIST_ADMIN_TOKEN -e staging
   # Optional for email admin sign-in and staging Stripe test-mode billing:
   printf '%s' "$RESEND_API_KEY" | lk cloud secret set RESEND_API_KEY -e staging
   printf '%s' "$STRIPE_SECRET_KEY" | lk cloud secret set STRIPE_SECRET_KEY -e staging
   ```

   `DATABASE_URL` and `LEPTOSKIT_DB_MAX_CONNECTIONS` are injected automatically by LeptosKit Cloud.

3. **Set variables and secrets for `canvist-dictation`**:

   ```sh
   cd services/dictation
   lk cloud var set CANVIST_DICTATION_PROVIDER deepgram -e staging
   openssl rand -hex 32 | lk cloud secret set CANVIST_DICTATION_TOKEN_SECRET -e staging
   printf '%s' "$DEEPGRAM_API_KEY" | lk cloud secret set CANVIST_DICTATION_PROVIDER_KEY -e staging
   ```

4. **Set variables for `canvist-website`**:

   ```sh
   cd website
   lk cloud var set CANVIST_CLOUD_URL "https://staging-canvist-cloud-ifiok.apps.leptoskit.dev" -e staging
   lk cloud var set CANVIST_CLOUD_URL "https://cloud.canvist.dev" -e production
   ```

5. **Attach and verify custom production domains**:

   ```sh
   (cd services/cloud     && lk cloud domain add cloud.canvist.dev -e production)
   (cd services/dictation && lk cloud domain add dictation.canvist.dev -e production)
   (cd website            && lk cloud domain add canvist.dev -e production)
   (cd website            && lk cloud domain add www.canvist.dev -e production)
   ```

   Publish the DNS records each command prints, then run `lk cloud domain verify <hostname> -e production`.

6. **Mint scoped CI tokens** and save `LEPTOSKIT_CLOUD_TOKEN` in the GitHub `staging` and `publisher` environments (`lk cloud token create`).

## Hosting cutover

Disconnect the previous host’s GitHub deployment sources for staging, previews, and production. Changing workflows alone leaves GitHub App deployments active. Check the repository’s deployment history after the next push to confirm only the intended staging workflow runs.

Before switching DNS, verify staging with the smoke test below. Back up production data, migrate it with writes paused, and verify the restored data and service readiness on the new origins. Preserve existing signing secrets for active sessions. Switch both the apex and `www` records, along with the API and dictation domains. Check `/healthz` and `/readyz` on each public hostname after DNS propagation. Keep the previous deployment available for rollback until traffic and data have been verified.

## How changes ship

- **Staging** deploys automatically on pushes to `main` touching app, website, or crate paths via [`.github/workflows/deploy-staging.yml`](../../../.github/workflows/deploy-staging.yml) (`lk cloud deploy -e staging`), or manually via workflow dispatch.
- **Production** deploys only from `app/v<version>` releases. When a release pull request merges, `release-pr.yml` tags it and dispatches [`.github/workflows/publish.yml`](../../../.github/workflows/publish.yml). Once dry-run image builds and checks pass, the `release` job deploys `canvist-cloud`, `canvist-dictation`, and `canvist-website` in dependency order with `lk cloud deploy -e production` before publishing the GitHub release draft. A failed deploy leaves the release a draft; roll back with `lk cloud rollback <deployment> -e production`.
- **Targeting LeptosKit 0.5.1:** `Cargo.toml` depends on `leptoskit_axum` `^0.5.1` from crates.io, `deny.toml` keeps `allow-git = []` because every LeptosKit crate resolves from crates.io, and [`.github/actions/setup-leptoskit/action.yml`](../../../.github/actions/setup-leptoskit/action.yml) installs the published `v0.5.1` release binary after verifying its SHA-256 checksum.

## Smoke & load testing

Check a deployment end to end with the smoke test (which creates a throwaway project, syncs real y-websocket and Hocuspocus clients, converts a document, and checks usage):

```sh
monosecret run -- \
	deno run --allow-net --allow-env services/cloud/tests/js/smoke.ts \
	https://staging-canvist-cloud-ifiok.apps.leptoskit.dev
```

Run the multi-room load test against staging:

```sh
monosecret run -- \
	deno run --allow-net --allow-env services/cloud/tests/js/load.ts \
	https://staging-canvist-cloud-ifiok.apps.leptoskit.dev 20 5 30 5
```

Preview cost and resolved process scale locally before deploying:

```sh
(cd services/cloud     && lk cloud estimate -e staging && lk cloud estimate -e production)
(cd services/dictation && lk cloud estimate -e staging && lk cloud estimate -e production)
(cd website            && lk cloud estimate -e staging && lk cloud estimate -e production)
```

## Spending controls & sizing

- Staging environments use `min = 0, sleep = "when-idle"` across all three projects so idle staging costs stay near zero.
- Production environments cap maximum replicas (`canvist-cloud`: Sync `1`, Convert `1–4`; `canvist-dictation`: `1–4`; `canvist-website`: `1–3`) with fixed per-replica memory and CPU limits from `[cloud.environments.production]`.
- Inspect monthly cloud usage with `lk cloud usage` and database backups with `lk cloud db backups -e production`.
- What keeps Sync cheap and fast remains unchanged: no caret echo, one batched Postgres flush per 250 ms tick (~17 KiB per socket, ~2.4 KiB per block in memory, 60 s idle eviction). See [self-hosting](../../src/cloud/self-hosting.md#scaling) for the underlying measurements.

## Follow-up roadmap: migrating `website/` to LeptosKit Web

Today `website/` remains an Astro 7 + TypeScript + CodeMirror static site deployed on LeptosKit Cloud behind Caddy so the infrastructure migration lands cleanly with zero regressions to the marketing pages, Pagefind search, or live playground. Once `leptoskit 0.5.0` ships, `website/` can migrate onto LeptosKit's native web stack in four incremental phases:

1. **Phase 1 — App shell & routing (`leptoskit_web` + `leptoskit_axum`):** Replace Caddy + Astro layout chrome with a Leptos SSR/islands binary built by `lk build`, serving precompressed static assets and `/healthz` + `/readyz` directly through `leptoskit_axum`, and proxying `/v1/events` + `/v1/admin/*` in Rust.
2. **Phase 2 — Documentation & search (`leptoskit_docs`):** Move `docs/src/` rendering, syntax highlighting, `llms.txt`, and static search from Astro + Pagefind onto `leptoskit_docs` so docs and crate readmes build in a single Rust pass.
3. **Phase 3 — Brand motion & live editor (`leptoskit_rive` + `leptoskit_canvist`):** Port the hero Wet Caret Rive animation to `leptoskit_rive` and replace the `@canvist/web` JS wrapper islands with native `leptoskit_canvist` components so the landing page editor compiles straight from the Rust workspace with no Node/wasm-pack stage in `website/Dockerfile`.
4. **Phase 4 — Playground & admin console:** Replace the CodeMirror playground and `/admin` dashboard pages with Leptos islands talking to `canvist-cloud`, retiring Deno/Astro from the website container build entirely.
