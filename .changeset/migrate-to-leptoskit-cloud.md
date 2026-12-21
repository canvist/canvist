---
"rust:canvist_cloud": feat
"rust:canvist_dictation_relay": feat
website: change
---

# Migrate hosted services and website deployment to LeptosKit Cloud

Deploy the website, Sync, Convert and Dictation together from one image in the `canvist` project. The root `leptoskit.toml` routes each API to its own process. Each environment has one deployment and rollback, with a shared Postgres database for Sync and Convert.

The services expose health and readiness probes, drain connections on shutdown and run as non-root users. Sync handles room persistence and Stripe reporting. The deployment workflows test the image and its service commands before release.
