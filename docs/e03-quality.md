# E03 — evidence-aware daily recommendations
Base: `63622d7bc6dcfa21b6cef2597fa0490848112afa`. Scope: top-10 daily recommendations only; not Growth. Synthetic post-collection/post-scoring evaluation, no external API, local model, production DB, or production deployment.

## Reproduced limitations
The original `web/recommend.rs::picks` balances profiles and unseen/oldest projects, but orders candidates within each tier by aggregate score and growth. It does not separately prioritize current profile evidence, utility or novelty and does not diversify documented upstream families. Two independent RED tests through the actual feed (13 synthetic backup/restore candidates) produced IDs [1,2,3,4,5,6,7,8,9,10], 9 relevant out of ten and one repeated documented upstream. Exact failures E03_STALE_PROFILE and E03_DUPLICATE_FAMILY; test exit 101.

## Change
`QualityE03` is the policy used by real GET/POST recommendation routes; `FrozenE01` is an explicit test control only. Both share the existing transaction, card and persistence path. No schema migration, score rewrite, history reset, or marks contract change.
- Same eligibility filters and highest-priority profile assignment; no change to Growth. Retain saved order; favor unseen before recycled, alternate profiles and older shows.
- Bound the lightweight reranking pool to 200 per assigned profile and seen/unseen tier, always retaining saved rows. Re-evaluate current profile metadata against the current profile; do not elevate an old README rule label without verifying its current content. Unknown evidence is not a negative judgement. For legacy scores with no components, preserve legacy ordering.
- Use positive utility and novelty score components independently, then the existing aggregate, priority and growth tie-breaks. These components are evidence proxies, not human relevance or proof of utility.
- Diversify exact GitHub identities linked by explicit validated fork parent, not name similarity or fixture family annotations. Follow links present in the bounded candidate pool; cycles are not proof. Preserve saved rows and allow fallback in small pools rather than drop eligible projects.
- Explain policy in existing recommendation UI; no API payload change.

## Before/after evidence
Frozen E01 SHA-256 (all unchanged):
- docs/e01-baseline.md: 1a429aec67d288ef2f037f216ef1b8a9faa7d68b25c09d22f132dba41eed5c35
- tests/fixtures/e01.json: 4108f422804627a86f19a57af77645aca0d0898d1b54a100996bdbc4a3873250
- tests/fixtures/e01_observed.json: 89c8b5e091ddfc90b8464394fd5da75419ad3495ee8f02f8fdeafeac79aacdb0
- src/web/recommend/e01.rs: 155df316721978c8c2520b76f0e215a60ccbcaccb43bfbefbbae8cc3197e668a

`e03_compare.rs` uses the same seed and fixed Moscow midnight, with independent reset of days/marks, preview, open, skip, reopen, AI scope, next day, history, fresh separate scopes. Actual old and new policy results (including ordering) are equal. Family labels are evaluator-only. Missing component/parent data in E01 means we do not claim an improvement on this fixture.

| Scenario | P@10 lower bound before → after | Duplicate family slots | Unjudged | Previously unseen |
|---|---:|---:|---:|---:|
| Fresh combined | 0.8 → 0.8 | 2 → 2 | 0 → 0 | 10 → 10 |
| Fresh AI | 0.8 → 0.8 | 1 → 1 | 0 → 0 | 10 → 10 |
| Fresh music | 0.8 → 0.8 | 1 → 1 | 0 → 0 | 10 → 10 |
| AI after combined | 0.6 → 0.6 | 0 → 0 | 2 → 2 | 10 → 10 |
| Next Moscow day | 0.3 → 0.3 | 0 → 0 | 5 → 5 | 10 → 10 |
| Independent fresh | 0.9 → 1.0 | 1 → 0 | 0 → 0 | 10 → 10 |

Independent GREEN IDs [12,5,7,1,13,4,10,6,11,9]. Independent judgement and family membership are NOT ranking inputs. Tests exercise small-pool fallback, same-day rating, history, next-day skip, separate utility and novelty with equal total, and deterministic bounded load. Load run: 1513 synthetic rows, five previews each, median 13.825 → 23.211 ms (increase 9.386 ms), max 25.404 → 29.160 ms. These are local measurement samples, not service-level or production latency evidence.

## Verification
- Isolated PostgreSQL + pinned cached Rust 1.100.1, no published ports or network outside shared loopback; 7 read-only mounts, pinned public defaults, no production/secret mounts.
- RED → GREEN target regressions; six E03 tests passed, frozen E01 test passed.
- Final `cargo fmt --all --check`, `cargo test --workspace --offline --locked --no-fail-fast -- --format terse`: 184 passed (142 unit + 42 integration), 0 failed, 2 existing opt-in ignored (Ollama/live sources); all 19 reliability passed.
- Final `cargo clippy --workspace --offline --locked --all-targets -- -D warnings`: exit 0. A test-only unused JSON warning was resolved by asserting the exact rating response, then re-running the entire sequence.
- All web JS syntax checks; `node --test tests/ui/architecture-coverage.cjs` 2/2. Browser smoke `tests/ui/recommend-quality.html` uses actual recommend.js, stub API, CSP no network, headless Chrome 390×844 and fresh separate profile; exact E03_BROWSER_PASS. Confirms sequence of cards, explanation, rating payload/pressed state, same day and archive. No live server/browser authentication or visual design claims. Reproduce by opening the file in isolated headless Chromium and checking the output element, not script source.
- `git diff --check` and all four E01 hashes verified. No production change.

## Limitations / gate
This is evidence-based reranking of the retained retrieval pool, not an exhaustive global ranker. A strong project outside that 200-row pool may still be missed. Metadata lexical matches do not prove semantic relevance; README-only evidence remains unknown in this ranker. Unknown family associations, mirrors without explicit upstream, non-GitHub sources, and repeated family across different days are not inferred. No real-data or external collection/model evaluation. Candidate is locally verified for separate PR review; the CI gate and any merge or rollout are separate decisions. No deployment requested or performed.
