# The image holds one static program and nothing else: no shell, no packages.
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
# The app and the client are not needed here.
RUN sed -i 's/^members = .*/members = ["crates\/proto", "crates\/ui", "crates\/server"]/' Cargo.toml
RUN cargo build --release -p brainlink-server && cp target/release/brainlink-server / && mkdir /data

FROM scratch
ARG VERSION=dev
LABEL org.opencontainers.image.title="BrainLink server" \
      org.opencontainers.image.description="Shared memory, chat and tasks for coding agents" \
      org.opencontainers.image.source="https://github.com/gingerthighs/brainlink" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.version="$VERSION"
COPY --from=build /brainlink-server /brainlink-server
COPY --from=build --chown=10001:10001 /data /data
USER 10001:10001
ENV BRAINLINK_DATA=/data PATH=/
VOLUME /data
EXPOSE 4817/udp 4818/tcp
HEALTHCHECK --interval=60s --timeout=5s --start-period=20s CMD ["/brainlink-server", "health"]
ENTRYPOINT ["/brainlink-server"]
