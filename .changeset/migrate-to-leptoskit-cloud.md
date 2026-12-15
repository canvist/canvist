---
"rust:canvist_cloud": feat
"rust:canvist_dictation_relay": feat
website: change
---

# Migrate hosted services and website deployment to LeptosKit Cloud

Port `canvist_cloud`, `canvist_dictation_relay`, and the website to LeptosKit Cloud (`leptoskit.workspace.toml`, per-app `leptoskit.toml` and `monosecret.toml` manifests, root `.leptoskitignore`, and GitHub Actions workflows).

- **`canvist_cloud`**: adopt `leptoskit_axum` (`Readiness`, `GracefulShutdown`, `serve_listener_with`, `shutdown_signal`) for `/healthz` and `/readyz` probes and platform drain delays, add rustls Postgres TLS support (`sslrootcert=` / `PGSSLROOTCERT` alongside webpki and system roots) and `LEPTOSKIT_DB_MAX_CONNECTIONS` pool sizing, scope the room flush loop and Stripe usage reporter to the Sync role, block Kubernetes internal DNS names in webhook SSRF checks, and run the container as numeric UID/GID `10001:10001`.
- **`canvist_dictation_relay`**: adopt `leptoskit_axum` (`Readiness`, `GracefulShutdown`, `serve_listener_with`, `shutdown_signal`) exposing both `/healthz` and `/readyz`, and run the container as numeric UID/GID `10001:10001`.
- **`website`**: add `/healthz` and `/readyz` handlers and upstream `Host` forwarding in `Caddyfile`, configure both `canvist.dev` and `www.canvist.dev` in production, use `LEPTOSKIT_PUBLIC_ORIGIN` in `astro.config.ts` and `website/Dockerfile`, and run Caddy as numeric UID/GID `10001:10001` with writable `/tmp` XDG paths.
- **CI, scripts, and docs**: update deployment and variable management in `publish.yml`, `deploy-staging.yml`, `services/cloud/stripe/setup.ts`, and internal/user docs with `lk cloud deploy`, `lk cloud secret set`, and `lk workspace check`.
