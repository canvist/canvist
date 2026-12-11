# canvist website: a static Astro build served by Caddy.
#
# Build from the repository root, because the site reads the docs, the brand
# assets and the canvist packages from the rest of the repo:
#
#   docker build -f website/Dockerfile .
#
# On LeptosKit Cloud, `website/leptoskit.toml` sets `context = ".."` and
# `dockerfile = "website/Dockerfile"` so the builder packs the repository root.

# The landing page embeds the live editor (`@canvist/web`) and renders its
# document at build time (`@canvist/ssr`), and the playground runs
# `@canvist/headless` and `@canvist/collab`. All of them build on
# `@canvist/core`, and are compiled from the crates here with the packages'
# own build scripts, as `web.yml` and `headless-js.yml` do.
FROM node:24.14.0-trixie-slim AS node
FROM rust:1.96.0-slim-trixie AS packages
# The image's toolchain is the one `rust-toolchain.toml` pins; naming it
# stops rustup from installing the toolchain file's editor components.
ENV RUSTUP_TOOLCHAIN=1.96.0 \
	CARGO_TERM_COLOR=never \
	CARGO_INCREMENTAL=0
COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules/npm /usr/local/lib/node_modules/npm
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
	&& rustup target add wasm32-unknown-unknown \
	&& cargo install --locked wasm-pack@0.14.0
WORKDIR /repo
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates crates
# Cargo reads every workspace member's manifest, even to build one crate.
COPY docs/Cargo.toml docs/Cargo.toml
COPY docs/src/lib.rs docs/src/lib.rs
COPY examples/desktop examples/desktop
COPY platforms/dart/rust platforms/dart/rust
COPY services/cloud services/cloud
COPY services/dictation services/dictation
COPY tools/footage tools/footage
COPY tools/wasm tools/wasm
COPY packages/canvist-core packages/canvist-core
COPY packages/canvist-headless packages/canvist-headless
COPY packages/canvist-collab packages/canvist-collab
COPY packages/canvist-ssr packages/canvist-ssr
COPY packages/canvist-web packages/canvist-web
# The site uses each package's `dist` and WebAssembly; their own
# dependencies are build tools, so `node_modules` goes once they're built.
RUN cd packages/canvist-core \
	&& npm ci \
	&& npm run build \
	&& for package in canvist-headless canvist-collab canvist-ssr canvist-web; do \
		(cd ../$package && npm ci && npm run build:wasm && npm run build) || exit 1; \
	done \
	&& rm -rf ../canvist-*/node_modules /repo/target

FROM denoland/deno:2.8.3 AS build
WORKDIR /repo
# What the site reads from the rest of the repo: the book, the brand assets,
# crate and package readmes (for /docs), and the packages built above, over
# their sources. The context is trimmed by Dockerfile.dockerignore.
COPY docs/src docs/src
COPY changelog.md changelog.md
COPY assets/brand assets/brand
COPY crates crates
COPY packages packages
COPY --from=packages /repo/packages/canvist-core packages/canvist-core
COPY --from=packages /repo/packages/canvist-headless packages/canvist-headless
COPY --from=packages /repo/packages/canvist-collab packages/canvist-collab
COPY --from=packages /repo/packages/canvist-ssr packages/canvist-ssr
COPY --from=packages /repo/packages/canvist-web packages/canvist-web
# A release commit rewrites the site's internal dependencies to versions
# that are not on npm yet; the site builds from the packages compiled above.
COPY tools/release/relink_workspace_deps.ts tools/release/relink_workspace_deps.ts
WORKDIR /repo/website
COPY website/package.json website/deno.json website/deno.lock ./
RUN deno run --allow-read --allow-write ../tools/release/relink_workspace_deps.ts \
	&& deno install --frozen
COPY website .
# The copy above restores the checked-in manifests, undoing the relink when
# a release commit rewrote them; relink again so the build resolves the
# packages compiled above.
RUN deno run --allow-read --allow-write ../tools/release/relink_workspace_deps.ts
# LeptosKit Cloud sets the public origin; SITE_URL overrides it.
ARG LEPTOSKIT_PUBLIC_ORIGIN
ARG SITE_URL
RUN deno task build

FROM caddy:2.11.6-alpine
RUN adduser -D -u 10001 -H canvist
COPY website/Caddyfile /etc/caddy/Caddyfile
COPY --from=build /repo/website/dist /srv
# Numeric UID:GID and writable /tmp XDG paths satisfy Kubernetes PodSecurity
# (`runAsNonRoot: true`, `readOnlyRootFilesystem: true`).
ENV XDG_CONFIG_HOME=/tmp/caddy/config \
	XDG_DATA_HOME=/tmp/caddy/data
USER 10001:10001
EXPOSE 8080
