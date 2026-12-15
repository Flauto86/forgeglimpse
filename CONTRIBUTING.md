# Contributing

Start with a small reproducible example. For UI changes, check the English and Russian flows and use synthetic profiles in screenshots. Keep the default installation usable without external tokens. Include a regression test with a behavior fix.

Use stable Rust with rustfmt and Clippy, Node.js for JavaScript syntax checks and PostgreSQL 16. Run from the repository root. Export `DATABASE_URL` for a disposable test server with a role allowed to create databases. SQLx creates isolated databases for integration tests. Keep your normal installation separate.

```sh
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets -- -D warnings
node --check web/app.js
cargo test --workspace --locked
```

Two opt-in tests use live public sources or local Ollama. Review them in `tests/` before running. CI uses the default suite and a clean Compose startup. The release workflow builds native archives and checksums for matching version tags after verification.

Submit changes under [AGPL-3.0-only](LICENSE). Use the [private reporting process](SECURITY.md) for security issues.
