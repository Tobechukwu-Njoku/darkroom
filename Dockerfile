# Build on the target platform so musl-gcc also builds the vendored C libraries natively.
FROM rust:1.100.1-bookworm@sha256:e8e9a26557403bec5a37ba8b0c3f57ec0992f984ade7dee820071ab418a86b85 AS build
RUN set -eu; \
    case "$(dpkg --print-architecture)" in \
        amd64) target=x86_64-unknown-linux-musl; extra=nasm ;; \
        arm64) target=aarch64-unknown-linux-musl; extra= ;; \
        *) exit 1 ;; \
    esac; \
    apt-get update; \
    apt-get install -y --no-install-recommends musl-tools $extra; \
    rm -rf /var/lib/apt/lists/*; \
    rustup target add "$target"; \
    echo "$target" > /target-triple

WORKDIR /src/rust
COPY defaults.json /src/
COPY unraid/Darkroom.xml /src/unraid/
COPY assets/icon.png /src/assets/
COPY assets/placeholders /src/assets/placeholders
COPY rust/Cargo.toml rust/Cargo.lock ./
COPY rust/assets assets
COPY rust/src src
ARG CARGO_BUILD_JOBS
ARG DARKROOM_BUILD_INFO
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    set -eu; \
    target="$(cat /target-triple)"; \
    cargo build --locked --release --target "$target"; \
    install -Dm755 "target/$target/release/darkroom" /rootfs/darkroom; \
    install -d -o 99 -g 100 -m 0755 /rootfs/photos /rootfs/config; \
    install -d -o 99 -g 100 -m 0775 /rootfs/app/.cache; \
    install -d -m 1777 /rootfs/tmp

FROM scratch
# CI adds the version, revision and created labels for each published build.
LABEL org.opencontainers.image.title="darkroom" \
      org.opencontainers.image.description="Photography portfolio with one site per container" \
      org.opencontainers.image.url="https://github.com/Tobechukwu-Njoku/darkroom" \
      org.opencontainers.image.source="https://github.com/Tobechukwu-Njoku/darkroom" \
      org.opencontainers.image.licenses="MIT"
COPY --from=build /rootfs/ /
WORKDIR /app
ENV PORT=8080 PHOTOS_DIR=/photos CONFIG_DIR=/config CACHE_DIR=/app/.cache
USER 99:100
EXPOSE 8080
ENTRYPOINT ["/darkroom"]
# If the server uses --app-root /site, match it in the Compose healthcheck:
# test: ["CMD", "/darkroom", "--app-root", "/site", "--healthcheck"]
HEALTHCHECK --interval=60s --timeout=5s --start-period=15s CMD ["/darkroom", "--healthcheck"]
