# E01 — frozen recommendation quality baseline

Status: measured on the synthetic, isolated PostgreSQL fixture on 2026-12-27. Parent revision: `c9fc448c1c9fa4a29ccb7e52d7592097439b6588`. No ranking formula or production deployment change.

## Protocol
- `tests/fixtures/e01.json`: e01-v1, 70 synthetic post-collection/post-scoring candidates (32 judged, 38 unjudged); independent profile relevance labels, Music Technology and Local AI starter profiles, shared families, fork/duplicate/mirror cases, high-star irrelevant and low-star relevant cases, unknown stars and historical snapshots. The fixture uses synthetic names and data, not fetched repositories.
- `src/web/recommend/e01.rs` uses the actual recommendation feed and rating handler on migrated SQLx test DB, with a private explicit clock seam. Moscow midnight is 2026-01-14 20:59:59 UTC → 21:00:00 UTC. Reset only fixture history/marks, run twice; test preview without persistence, same-day reopening, shared mark exclusion, scope, next day and historical reopening. Production routes use the ordinary clock. Growth uses the actual ranker, independently, with fixed observation time.
- Reproduce on a disposable migrated PostgreSQL test environment with the repository's existing reliability runbook and public default settings: `cargo test --offline --locked --lib e01_frozen_baseline -- --nocapture`. Never use production DB. The test itself constructs a synthetic configuration. It prints `E01_RESULT` and checks the frozen output ordering against the observed baseline; snapshot changes require explicit review, not automatic re-recording.

## Observed recommendation results

| Scenario | Precision@10 lower bound | Judged precision | Judged retrieval | Family duplicate slots | Unjudged | Unseen |
|---|---:|---:|---:|---:|---:|---:|
| Fresh combined | 8/10 | 8/10 | 10/32 | 2 | 0 | 10 |
| Local AI | 8/10 | 8/10 | 10/16 | 1 | 0 | 10 |
| Music Technology | 8/10 | 8/10 | 10/17 | 1 | 0 | 10 |
| AI after combined | 6/10 | 6/8 | 8/16 | 0 | 2 | 10 |
| Next Moscow day | 3/10 | 3/5 | 5/32 | 0 | 5 | 10 |

All feeds returned 10 unique project IDs. Same-day reopen and historical view preserve all positions, including marked ID 18, whereas later selection excludes that global skip; all ten next-day candidates were unseen relative to both prior scopes. Fresh combined source mix 10 GitHub; each other row 9 GitHub / 1 GitLab. Multi-membership counts appear in the machine-readable snapshot; they are not exclusive categories. Family duplicate slots are total slots minus unique synthetic families (not canonical duplicate IDs). Judged retrieval is retrieved judged candidates / all judged candidates in that fixture scope, not recall of all relevant repositories. Lower-bound P@10 treats unjudged as unknown, not known irrelevant; judged precision uses only judged results. Next-day quality cannot be inferred from that lower bound alone.

## Separate Growth result
50 unique IDs, 2 repeated family slots, observed coverage value 67 (ranker's own coverage field). Seven-day stars 62 eligible / 50 returned; percent 61 / 50. Thirty-day stars 62 / 50; percent 57 / 50. Commits/PRs: zero eligible by design (null activity metrics), not evidence of zero real activity. No P@10 comparison to the recommendation feed.

## Timing and external requests
Observed local isolated run (unoptimized Rust 1.100.1): first scenario 79.019 ms, reset repeat 46.050 ms, Growth 5.451 ms. Two scenarios with 8 feed calls and 1 rate call each; Growth twice. No external API requests, model calls, or collection: network-none PostgreSQL namespace and cached dependencies. These are local aggregate scenario timings, not production latency distributions or API quota measurements. Actual upstream retrieval, raw scoring and live candidate distribution remain outside this synthetic baseline.

## Regression criteria and next work
Ordering snapshot equality, identical reset runs, no duplicate IDs, 10 persisted positions for fresh scopes, no persistence in preview, mark respected on future selections, Moscow day boundary/history stable, Growth limit 50 and deterministic order. The observed semantic duplicates and label-coverage gaps are findings, not targets to optimize in E01. Next stages should expand independent labels and compare ranking changes against this baseline, including diverse relevance and real retrieval under a separately approved read-only protocol. Do not claim production quality from the fixture.

Full raw measurements: `tests/fixtures/e01_observed.json`. Time values are observational and intentionally not asserted.
