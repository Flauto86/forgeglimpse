# E02-Fix — revision-bound architecture evidence

Base revision: `686555caf0220b2adf2a18df58a509526d397d98` (merged E02 audit PR #3). This change addresses the two reproduced limitations in `docs/e02-architecture.md` and a deterministic stale-worker completion. No ranking formula, database schema, production data, or deployment changes.

## Contract and implementation

- `src/readmes/library.rs`: the immutable Git tree SHA and selected path/blob/kind manifest are published with inventory and file jobs in one transaction. Selected child jobs record the tree SHA. A completion must still match the claimed revision, expected blob and architecture-requested mode; a stale completion cannot replace a newer pending tree. Ready identical blobs can be reused when selected by a new tree. Raw HEAD fetching still independently checks the expected Git blob before storing; moving HEAD is not treated as proof of the wrong blob.
- `src/web/architecture.rs`: repeatable-read read-only transaction observes one consistent inventory/jobs/archive snapshot. A source must have an exact selected path and expected blob (canonical root README alias only with exact full bytes). Full Git blob hash is checked before text is truncated for analysis. Proof includes saved tree SHA, blob, computed SHA-256 digest, doc ID, path and line. Snapshot SHA is **not a claim about latest HEAD**. Separate metadata hints, historical/outside-selection archive count and unverified archive count; those sources do not enter verified graph or adaptation analysis. Legacy inventory without selected manifest fails closed, but archived document access remains available. No data backfill fabricates provenance.
- Coverage: selected count is the denominator; reviewed, pending, unavailable, changed, unknown and excluded selection budget are explicit. A listing can be complete without a complete review. Terminal failures count against coverage; partial output, excluded paths and pending/failed refresh prevent a complete claim. No missing source implies absence of a component. UI shows tree snapshot, counts, warnings and unverified hints separately.
- No new migration: existing JSON inventory and revision columns carry this contract. Old archived documents remain intact. An existing legacy inventory needs a new collection to obtain a verified manifest. Do not reconstruct claims or automatically migrate old evidence.

## Proof of fixes

| Reproduction | RED before runtime changes | GREEN after |
|---|---|---|
| Selected Flask blob versus removed FastAPI and newer mismatched Django | Current graph contained stale evidence | Only matching Flask proof, correct tree/blob, two archived versions outside sample |
| One of two selected files terminal 404 | total 1 instead of 2 | total 2, reviewed 1, unavailable 1, incomplete |
| Old tree worker completion after job revision changes | Replaced newer inventory and closed pending | Newer pending inventory retained, old file job absent |
| Corrupt bytes labeled with expected blob, pending selected file, then refresh | Additional regression | No false proof, changed/pending explicit; matching bytes reused under replacement tree, proof identifies new SHA |
| Legacy/no manifest and another project's documents | Existing regression updated | No verified graph from legacy; source view isolated, read does not enqueue, collection restrictions preserved |

Full test command on isolated PostgreSQL 16 (synthetic, network none, no ports/mounts except tmpfs; Rust loopback namespace, seven read-only project mounts, pinned public defaults):
```sh
cargo fmt --all --check
cargo test --workspace --offline --locked --no-fail-fast -- --format terse
cargo clippy --workspace --offline --locked --all-targets -- -D warnings
node --test tests/ui/architecture-coverage.cjs
```
Results: 136 unit + 42 integration = **178 passed, 0 failed, 2 opt-in ignored** (live API and Ollama). All 19 reliability tests passed. fmt, strict Clippy (Rust 1.100.1), all web JS syntax and diff-check passed. 2 Node rendering tests passed and are wired into existing CI. Independent headless Chrome on local synthetic fixture at 390×844 reported `E02_BROWSER_PASS`, including final UI wording. Browser harness uses actual component and synthetic API/helper data, not live deployment. No claim of measured real-world accuracy, full semantic coverage, security, or production latency. No live external repositories or production database used.

## Rollout boundaries

Local GO for a separate PR, subject to both GitHub CI jobs. NO-GO for deployment without separately authorized rollout and representative migration/backup/smoke validation. Git tree identity is a saved observation; no guarantees about latest default branch if collection fails or lags. Content analysis is bounded heuristics, not executed behavior. The existing audit remains the record of original observed defects.
