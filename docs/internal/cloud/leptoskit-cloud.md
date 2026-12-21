# Canvist on LeptosKit Cloud

Run deployment commands from the repository root. The [manifest](../../../leptoskit.toml) targets one [LeptosKit Cloud](https://cloud.leptoskit.dev) project, `ifiok/canvist`. Each deployment builds the [same image](../../../Dockerfile) for four processes. Deploying or rolling back an environment updates all four together.

| Process         | Public routes                                                                                          | Production replicas |
| --------------- | ------------------------------------------------------------------------------------------------------ | ------------------- |
| Website (Caddy) | Site, docs, playground, admin UI and static files                                                      | 1–3                 |
| Sync            | Sync and Hocuspocus sockets, tokens, documents, webhooks, usage, events, billing, Stripe and admin API | 1                   |
| Convert         | `/v1/convert`                                                                                          | 1–4                 |
| Dictation       | `/v1/dictation`                                                                                        | 1–4                 |

LeptosKit ingress routes each API prefix to its service on the same origin. Register new API prefixes under the corresponding `[services.*].routes` in the manifest. Public routes allow the platform to wake sleeping processes where the cluster supports it. The website has no upstream URL to configure. The ingress applies the same paths to all attached domains, including the legacy API hostnames.

The image starts Caddy by default. LeptosKit starts the Rust processes at `/app/services/{sync,convert,dictation}`. Sync and Convert use the same binary with distinct `CANVIST_ROLE` settings in the manifest. Only Sync runs the room flush loop and Stripe usage reporter. Keep a single Sync replica because active Yjs rooms live in process memory.

- **Managed Postgres with TLS and pool caps:** `[db] dialect = "postgres"` provisions a managed Postgres database (`[cloud.database] size = "shared", backups = "daily"`), and `[services.convert]` sets `share_database = true` and `pool = 4` so both Sync and Convert share one `DATABASE_URL` secret while respecting the cluster's connection budget via `LEPTOSKIT_DB_MAX_CONNECTIONS`. `PgStore` uses `tokio-postgres-rustls` whenever `sslmode` is not `disable`, trusting webpki roots, system roots, and any private CloudNativePG CA passed through `PGSSLROOTCERT` or `sslrootcert=`.
- **Health probes & graceful shutdown:** Built on `leptoskit_axum` (`Readiness`, `GracefulShutdown`, `serve_listener_with`, `shutdown_signal`). `/healthz` returns `200 ok` with `Cache-Control: no-store`. `/readyz` returns `200 {"ready":true,"failing":[]}` when ready and `503 {"ready":false,"failing":[...]}` when shutting down or when Postgres cannot be reached. On `SIGTERM`, readiness fails immediately for `GracefulShutdown::DEFAULT_DRAIN_DELAY` (5 seconds) so ingress stops routing traffic before WebSockets close with `1012`, rooms flush and compact, and queued webhooks/Stripe usage drain.

## First deployment

Check for existing resources first. Project creation includes production. Run each creation command only if the corresponding resource is missing.

```sh
lk cloud login
lk cloud project list --org ifiok
lk cloud project create canvist --org ifiok
lk cloud env list
lk cloud env create staging
```

### Environment configuration

LeptosKit makes environment secrets available to the processes in that environment. Use separate staging and production credentials. Sync and Convert share managed Postgres. LeptosKit supplies `DATABASE_URL` and `LEPTOSKIT_DB_MAX_CONNECTIONS`.

For a **new** staging environment, run the following once. For a migration, preserve existing signing keys and admin credentials to keep sessions and clients working. Use the hostname reported by `lk cloud status -e staging` if it differs from the default.

```sh
lk cloud var set CANVIST_DICTATION_PROVIDER deepgram -e staging
openssl rand -hex 32 | lk cloud secret set CANVIST_TOKEN_SECRET -e staging
openssl rand -hex 32 | lk cloud secret set CANVIST_ADMIN_TOKEN -e staging
openssl rand -hex 32 | lk cloud secret set CANVIST_DICTATION_TOKEN_SECRET -e staging
printf '%s' "${DEEPGRAM_API_KEY:?}" | lk cloud secret set CANVIST_DICTATION_PROVIDER_KEY -e staging
```

For optional email sign-in, configure all four values together. Setting admin emails on a public domain requires a Resend key.

```sh
printf '%s' "${RESEND_API_KEY:?}" | lk cloud secret set RESEND_API_KEY -e staging
lk cloud var set CANVIST_ADMIN_EMAILS "owner@canvist.dev" -e staging
lk cloud var set CANVIST_ADMIN_URL "https://staging-canvist-ifiok.leptoskit.dev/admin" -e staging
lk cloud var set CANVIST_MAIL_FROM "canvist <admin@canvist.dev>" -e staging
```

[Configure Stripe](billing-operations.md) for test billing. Repeat setup with production credentials, `-e production` and the production admin URL `https://canvist.dev/admin`.

### Deployment credentials

Mint separate project-scoped tokens from the root with `lk cloud token create canvist-staging --project canvist --scope deploy` and `lk cloud token create canvist-production --project canvist --scope deploy`. Save the values as `LEPTOSKIT_CLOUD_TOKEN` in the GitHub environments `staging` and `publisher` respectively. The token scope covers the project, including both environments. Restrict which branches can use the secrets. The workflows default to `https://cloud.leptoskit.dev`.

### Production domains

Check that the plan supports the production sizes, always-on processes and custom domains. Add each hostname with `lk cloud domain add <hostname> -e production`, publish the supplied DNS records at cutover and run `lk cloud domain verify <hostname> -e production`. The manifest lists `canvist.dev`, `www.canvist.dev`, `cloud.canvist.dev` and `dictation.canvist.dev`.

## Hosting cutover

Disconnect the previous host’s GitHub deployment sources for staging, previews, and production. Changing workflows alone leaves GitHub App deployments active. Check the repository’s deployment history after the next push to confirm only the intended staging workflow runs.

Before switching DNS, verify staging with the routing checks below. Back up production data, migrate it with writes paused, and verify the restored data and service readiness on the new origins. Preserve existing signing secrets for active sessions. Switch both the apex and `www` records, along with the API and dictation domains. Check `/healthz` and `/readyz` on each public hostname after DNS propagation. Keep the previous deployment available for rollback until traffic and data have been verified.

## How changes ship

- [Staging](../../../.github/workflows/deploy-staging.yml) runs `lk cloud deploy -e staging` on relevant pushes to `main` and on manual dispatch.
- [Production](../../../.github/workflows/publish.yml) runs `lk cloud deploy -e production` for an `app/v*` release before publishing the GitHub draft. Roll back all processes together with `lk cloud rollback <deployment> -e production`.
- Dry runs build and exercise the shared image. To reproduce locally, run `docker build -t canvist:dry-run .` and `python3 tools/release/test_cloud_image.py canvist:dry-run`. Each process has its own probes. The public `/readyz` checks the website only, so also test the API and WebSockets.

## Verify routing

Check all four processes on the staging hostname. These GET requests should reach Caddy (200), Sync (401 without credentials), Convert (405 because it requires POST) and Dictation (400 or 426 without a WebSocket upgrade). A 404 indicates a missing route.

```sh
origin=https://staging-canvist-ifiok.leptoskit.dev
for path in /readyz /v1/usage /v1/convert /v1/dictation; do
    curl -sS -o /dev/null -w "$path %{http_code}\n" "$origin$path"
done
```

Before switching production traffic, also verify an authenticated conversion, an edit over a Sync WebSocket and a Dictation session against the configured provider.

Preview cost and resolved process scale locally before deploying:

```sh
lk cloud estimate -e staging
lk cloud estimate -e production
```

Staging requests zero to one `xs` replicas per process. The current cluster keeps one replica running for each process because it cannot wake them on request. The shared database requires manual backups even though the manifest requests daily backups. Check the live plan with `lk cloud estimate -e staging` before relying on either feature. Inspect monthly usage with `lk cloud usage` and database backups with `lk cloud db backups -e production`.

## Follow-up roadmap: migrating `website/` to LeptosKit Web

Today `website/` remains an Astro 7 + TypeScript + CodeMirror static site deployed on LeptosKit Cloud behind Caddy so the infrastructure migration lands cleanly with zero regressions to the marketing pages, Pagefind search, or live playground. `website/` can migrate onto LeptosKit's native web stack in four incremental phases:

1. **Phase 1 — App shell & routing (`leptoskit_web` + `leptoskit_axum`):** Replace Caddy + Astro layout chrome with a Leptos SSR/islands binary built by `lk build`, serving precompressed static assets and `/healthz` + `/readyz` directly through `leptoskit_axum`, and keeping API paths on the ingress.
2. **Phase 2 — Documentation & search (`leptoskit_docs`):** Move `docs/src/` rendering, syntax highlighting, `llms.txt`, and static search from Astro + Pagefind onto `leptoskit_docs` so docs and crate readmes build in a single Rust pass.
3. **Phase 3 — Brand motion & live editor (`leptoskit_rive` + `leptoskit_canvist`):** Port the hero Wet Caret Rive animation to `leptoskit_rive` and replace the `@canvist/web` JS wrapper islands with native `leptoskit_canvist` components so the landing page editor compiles straight from the Rust workspace with no Node/wasm-pack stage in `Dockerfile`.
4. **Phase 4 — Playground & admin console:** Replace the CodeMirror playground and `/admin` dashboard pages with Leptos islands talking to `canvist-cloud`, retiring Deno/Astro from the website container build entirely.
