# Test-only dependency/toolchain image. Build with a context of just public Cargo.toml and Cargo.lock.
FROM rust@sha256:e7e97f5b70b6b2ddad4aa07a235d2cf56863618ea254483aebf9e93fbac6f3bc
LABEL org.forgeglimpse.purpose="isolated-reliability-test-only"
WORKDIR /seed
COPY Cargo.toml Cargo.lock ./
RUN rustup component add clippy rustfmt && mkdir -p src && printf 'fn main() {}\n' > src/main.rs && cargo fetch --locked
WORKDIR /work
