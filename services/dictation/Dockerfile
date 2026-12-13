# The canvist dictation relay: the `canvist-dictation` binary on a minimal
# distroless Debian base.
#
# Build from the repository root, which the workspace needs:
#
#   docker build -f services/dictation/Dockerfile -t canvist-dictation .

FROM rust:1.96.0-slim-trixie AS build
WORKDIR /src
# The image's toolchain is the one `rust-toolchain.toml` pins; naming it
# stops rustup from installing the toolchain file's editor components.
ENV RUSTUP_TOOLCHAIN=1.96.0 \
	CARGO_TERM_COLOR=never \
	CARGO_INCREMENTAL=0 \
	CARGO_PROFILE_RELEASE_STRIP=symbols
COPY . .
RUN cargo build --release --locked -p canvist_dictation_relay --bin canvist-dictation \
	&& cp target/release/canvist-dictation /usr/local/bin/canvist-dictation \
	&& rm -rf target

# Match Debian 13 (trixie) glibc from the builder; distroless ships CA roots
# and the `nonroot` user (65532:65532) without a shell or package manager.
FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /usr/local/bin/canvist-dictation /usr/local/bin/canvist-dictation
# Numeric UID:GID satisfies Kubernetes PodSecurity `runAsNonRoot: true`.
USER 65532:65532
ENV CANVIST_LOG_FORMAT=json \
	PORT=8080
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/canvist-dictation"]
