---
"@canvist/web": fix
website: fix
---

# Patch Vite past the dev-server module injection advisory

Vite 8.3.4 is inside the affected range for GHSA-p4f5-76q4-ffq7 (CVE-2026-140097). `@canvist/web` and the web example now resolve Vite 8.4.0. The website lock resolves Vite 8.4.0, with Rolldown 1.3.4, through an npm override of `^8.3.7`.
