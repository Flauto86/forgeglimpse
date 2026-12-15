# syntax=docker/dockerfile:1
FROM rust:slim-bookworm AS build
WORKDIR /work
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/work/target,sharing=locked cargo clean --release -p forgeglimpse && cargo build --release --locked && cp target/release/forgeglimpse /forgeglimpse
FROM debian:bookworm-slim
WORKDIR /app
COPY --from=build /forgeglimpse .
COPY LICENSE ./LICENSE
USER 65532:65532
ENTRYPOINT ["/app/forgeglimpse"]
CMD ["serve"]
