# Configuration

For the first run use the wizard. Everyday choices are stored in PostgreSQL. Keep private settings out of version control. The language selector only changes the current browser.

## Search profiles

A profile is a named set of search and matching rules. Up to 100 profiles can be saved. The app still performs general discovery when there are no profiles. In Settings you can add, remove and edit profiles, import one JSON object or an array, or export all profiles as JSON. The import limit is 1 MiB. Review imported rules before saving.

```json
{
  "id": "notation",
  "title": "Sheet music",
  "keywords": ["musicxml", "sheet music"],
  "synonyms": ["optical music recognition"],
  "topics": ["music-notation"],
  "languages": [],
  "exclude": ["course homework"],
  "min_age": 0,
  "max_age": 730,
  "priority": 7,
  "sources": ["*"],
  "interval_minutes": 360
}
```

- Use a unique ID of 1–50 ASCII letters, digits, underscores or hyphens. Give the profile a title and at least one keyword.
- Any keyword, synonym, topic or programming language may match. Exclusions take precedence. Text matches use case-insensitive word boundaries.
- Age limits are in days. A positive minimum excludes projects of unknown age. Priority ranges from 1 to 10.
- `["*"]` accepts all enabled sources. A narrower list such as `["github","gitlab"]` only considers those sources. A profile cannot turn on a disabled source.
- The interval sets when a profile becomes due. Source quotas, scheduling and the per-scan query budget can delay the next request.

Saving a profile updates current matches and scores without changing historical snapshots. Newly added or edited profiles with enabled sources get a targeted search in the background. **Search now** puts one saved profile in the same queue. A pending request survives a restart and repeated clicks reuse it. You can open a saved profile directly at `#projects/<profile-id>`.

A targeted search uses up to six GitHub terms and up to three terms per other enabled source within the project limit. Some feeds only support local filtering of recent entries. Short platform aliases are supported for Avito, VK and MAX Messenger. Include `MAX messenger` to distinguish it from an unrelated use of `max`. Results are candidates based on metadata. Verify actual support in the project documentation.

These searches share the collection lock with scheduled scans. They do not postpone the next general scan, trigger automatic model calls or send immediate Telegram alerts. A later scheduled digest may include matching projects. The next check shown is an estimate subject to per-source quotas and availability.

See [four examples](../examples/profiles). JSON is for the browser. TOML examples can be combined in `config/profiles.toml`. Keep unique IDs. The app reads files at startup. Settings saved in the UI override the lists, mode and integration choices. Restore TOML defaults from Settings to discard those overrides.

## Optional connections

Copy `.env.example` to `.env` alongside the executable or Compose file. Keep `DATABASE_URL` for native runs. Restart the native app or run `docker compose up -d --force-recreate app` after changing environment variables. For TOML edits use `docker compose restart app`.

| Connection | Configuration |
| --- | --- |
| GitHub | Public searches work without a token. An optional `GITHUB_TOKEN` can increase quotas. Use only public read access. |
| Reddit | Set a valid `REDDIT_TOKEN` for the Reddit OAuth API and select Reddit in Settings. |
| RSS | Add HTTPS feed URLs to `scanner.rss` in `config/settings.toml` and select RSS. The collector looks for repository links. |
| Telegram | Set `TELEGRAM_BOT_TOKEN` and a positive numeric `TELEGRAM_CHAT_ID` for your private chat. Start the bot in Telegram and enable notifications in Settings. Only one polling process should use this token. |
| Ollama | Install a chat model locally, use **Check models** and select it. The endpoint defaults to `http://127.0.0.1:11434` for native runs and `http://host.docker.internal:11434` in Compose. |

Telegram supports `/today`, `/week`, `/stats`, `/clusters`, `/profile ai`, `/search midi`, `/watch owner/repo`, `/unwatch owner/repo` and `/inspect owner/repo`. Set digest hours in `[telegram]` using Moscow time.

### Saved AI connections

Open **AI connections** in the wizard or Settings. Adding an account lists its models. Choose the model separately for each task under **Models by task**. Click **Save model choices** before leaving. These choices persist after restart. They are independent of profile import, export and restoring TOML defaults.

| Connection | Setup and limitations |
| --- | --- |
| ChatGPT | Continue in your browser on the same machine, sign in and authorize eligible plan usage. The app uses its own registration, the account-specific model catalog and the [public Responses API](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference). A separate Codex installation is unnecessary. Review quotas in [ChatGPT settings](https://chatgpt.com/settings/usage). |
| OpenRouter | Sign in using [OAuth with PKCE](https://openrouter.ai/docs/guides/overview/auth/oauth) or enter an existing API key. Disconnect removes the local key. Manage keys at [OpenRouter](https://openrouter.ai/settings/keys). |
| Ollama | Select **Find local models** to query the installed catalog. Only use chat models that support JSON output. |
| Claude | Enter your Anthropic API key. The model must support [structured outputs](https://platform.claude.com/docs/en/build-with-claude/structured-outputs). |
| OpenAI API | Enter an API key for chat completions. Usage is billed to the API account. |
| OpenAI-compatible | Enter a trusted public HTTPS API base on port 443 ending in `/v1`. Use a dedicated key. The service needs `GET /models` and `POST /chat/completions` with JSON Schema support. Private addresses and redirects are blocked. |

Use one account per provider. To switch ChatGPT accounts, disconnect and forget the saved registration. Sign-in links expire after ten minutes and work once. Complete the browser flow on the computer running the service. If the catalog cannot be loaded, refresh models. Availability depends on the account and provider. Reconnect after revoked access. See [storage and backup](../SECURITY.md).

**Project analysis** and **commercial potential** override their respective scan tasks. An explicit assignment enables that task even if the older general AI toggle is off. The limit is `llm.max_projects` projects per scan. A daily digest assignment adds a short introduction to the existing Telegram list when daily notifications are enabled. On failure, the original list still goes out. Cloud assignments require confirmation before saving. Future scans and digests may incur charges. Unassigned tasks follow the original configuration. The explicit `ollama-batch` command always remains local.

### Optional drafts

The wizard and Settings both support manual entry without AI. **Add profile** requires only a name and keywords. Advanced options include an automatically assigned ID, editable search rules, priority, sources and scheduling.

For a saved draft, choose **Create from a description** and use the saved model. Confirm each cloud request. For a one-time cloud draft, select OpenAI or OpenRouter, enter your own API key and click **Connect**. The app checks the provider and lists candidate models. Actual access, pricing and structured output support depend on the selected model and account. Review the confirmation before sending. A failed request leaves the description available for editing. There is no automatic provider fallback.

The one-time draft key stays in browser memory while connected and passes through the local server for each request. Disconnect, change the provider or complete a draft to clear the connection. This never enables recurring cloud analysis. The draft feature does not use the server's analysis key.

See [OpenAI structured outputs](https://developers.openai.com/api/docs/guides/structured-outputs/) and [OpenRouter structured outputs](https://openrouter.ai/docs/guides/features/structured-outputs).

Ollama profile drafting is independent of automatic analysis. Enter a short description, generate a draft, review its terms and save. If Docker cannot reach an Ollama instance bound to host loopback, try the native app. Keep Ollama private. Embeddings require a separate installed model specified in `llm.embedding_model`. Automatic analysis is disabled initially and limited to two projects per scan by default.

## Manual jobs

Run the following from the extracted directory. In PowerShell replace `./forgeglimpse` with `.\forgeglimpse.exe`. In Compose use `docker compose exec app /app/forgeglimpse` in its place.

```sh
./forgeglimpse health
./forgeglimpse scan
./forgeglimpse inspect rust-lang/rust
./forgeglimpse ollama-batch catalog
./forgeglimpse ollama-batch catalog --follow
./forgeglimpse ollama-batch catalog --retry-failed
```

The manual scan starts immediately, even before setup. Run it when no other scan is active. Keep the app running for `health`.

### Continuous local analysis

Configure a local Ollama model in `config/settings.toml`. The optional worker uses only local models, independently of the AI settings for regular scans. Run `docker compose up -d --build ollama-batch` or start the native command with `--follow`. Without that flag the native command processes a fixed snapshot and exits.

The worker checks PostgreSQL at startup and every 15 seconds, including while a model responds or the queue is empty. A profile search, scheduled scan or manual import that stores a new project and snapshot makes it eligible. The latest available snapshot is pinned when a project joins the queue. Repeated measurements alone do not enqueue it again. The default queue is `catalog`. Resume with the same name and models to keep pending jobs, progress and attempt counts. A different name starts a separate pass.

Only one worker runs at a time. Open **AI queue** to control the continuous worker. Pause lets the current project finish. It survives a restart and keeps discovering new arrivals. Resume allows the next job to start. Search by name or `#ID` to move one waiting project to the front, or choose a profile to prioritize all its pending matches in their existing order. After three unsuccessful attempts a job moves to the failed list. Resolve the problem, then choose **Retry all failed** to reset those attempts. The dashboard refreshes every five seconds. If the worker stops, its last checkpoint remains visible and controls are disabled.

Throughput counts successful projects over the last 20 attempts, including time spent on failed attempts and scheduled retry delays. The estimate assumes no new arrivals and similar load. It is hidden while paused, offline or without a successful sample. The worker sends up to eight pinned snapshots together for embeddings, with single-project fallback. Text analyses still run separately. Inspect the worker log for `Ollama timings` to compare request time, model load, prompt evaluation and generation. See [local model comparison](ollama-benchmark.md).

Use `docker compose stop ollama-batch` to stop the process. Start it again with `docker compose up -d ollama-batch`. The native `--retry-failed` flag can be combined with `--follow`. A saved pause remains in effect until you resume it.

### Rechecking enriched projects

A local review uses the current project evidence, including README content received after the pinned snapshot. On upgrade the worker revisits only tasks whose latest local result was insufficient if a README of at least 100 characters or a description of at least 50 has arrived. New material and substantial edits to the observed README, description, release notes or changelog can trigger another review. Only the first 1,200 characters per field are considered. A material edit changes at least five distinct words and at least 20% of the combined vocabulary. For newly available evidence, missing sections are prioritized. For material changes both sections are reconsidered.

Review tasks coalesce by project. A successful section is cached by revision across retries. Earlier answers and the original project snapshot are preserved. The queue counts each project once, including pending reviews. A recheck can therefore decrease the completed count temporarily. It does not regenerate embeddings or route data to cloud services.

## Catalog search

`GET /api/catalog?q=audio%20rust&page=0&page_size=25` searches the full local catalog, with zero-based pages up to 100 rows each. Matching is case-insensitive and literal. All distinct whitespace-separated terms (up to 16, 256 characters total) must occur in the same project, possibly in separate fields or archived documents. PostgreSQL refreshes search text in the same transaction as inserts, edits and deletions. Profile titles are looked up live. The web app uses `/api/state?compact=true` for navigation and requests individual pages. The previous full state endpoint can now return large responses.

## Alternatives

The built-in profile starts after setup and local indexing. It runs once on first activation and after each scheduled scan. Each enabled adapter receives one rotating public phrase with a limit of 30 results or the lower configured per-source limit. GitHub uses recent updates without a star threshold. Feed adapters filter the available entries. API and feed limits prevent exhaustive coverage. A partial response keeps its results and retries the same phrase. Delays start at 15 minutes and double up to 8 hours. The source panel shows the latest 30 gaps.

Pause the profile on **Alternatives** to stop new targeted searches and automatic collection requests. Existing jobs finish. Local indexing and ordinary scans continue. Targeted discovery does not call cloud models or send Telegram notifications. A running local follow queue prioritizes pending alternatives after manual choices and growth picks. Rejection at project level excludes the project from automated follow-up by this profile. Ordinary discovery and explicit bookmarks remain independent.

The index uses multilingual text rules. It keeps original detection dates and event history when a match disappears. GitHub fork links need parent metadata. Archival and resumption require explicit state changes. There is no inference from silence. Two old GitHub candidates can be revisited within the normal scan budget. Other sources update when observed again.

Measurements use the union of selected current profile matches or the whole catalog and a rolling 7 or 30 days ending at preview time. Local unique projects are counted by first observation. Interesting and Using count as useful among all current marks. Delay is the mean from known valid creation dates to first observation. Supply raw pre-deduplication totals, API calls, elapsed seconds and peak MiB from a separate measurement if available. Candidate figures and evidence are entered manually. The latest ten snapshots per selection are displayed locally. No private profile is sent to a candidate.

## Architecture analysis

The report inspects up to 4,000 indexed paths and 24 latest saved files, up to 98,304 characters per file. GitHub architecture collection prioritizes manifests, entry points, handlers, storage and workers, up to 12 source or configuration files and eight secondary documents plus the main README. It shares the existing host quotas and retry schedule. Selection is bounded and can miss modules. Review file references and verify runtime behavior separately.

## GitHub growth

Open **Growth** or read `GET /api/growth`. For each of 7 and 30 days, the app ranks positive absolute and percentage star gains, commits on the default branch and newly created PRs of all states. The last observation must be at most seven days old. For stars, the nearest baseline can be up to 15 minutes newer or 1 day (weekly) or 3 days (monthly) older than the target. A zero baseline excludes percentage growth. Each row shows actual dates.

A separate background queue samples public GitHub repositories when setup is complete, GitHub is enabled and `scanner.detail_limit` is positive. It gives two turns to priority picks (watched, profile matches, project score) and one to the oldest due repository. Complete checks are due again in 24 hours. Incomplete measurements normally retry in 12 hours. Each sample uses up to six requests. The worker reserves API capacity for discovery, follows rate limit headers and backs off before a long-cycle scan without a token. With a large catalog and no token, coverage can be partial. See **Growth** for actual coverage, outstanding jobs and timing.

Detailed GitHub checks rotate according to `scanner.detail_limit`. They may request two filtered commit counts and up to three pages of 100 pull requests. Incomplete windows and missing measurements stay unranked. The lists cover the observed catalog, not all of GitHub.

Save **Top 50** (default) or **Top 100** for the shared limit. The worker takes one position per list in turn and keeps all reasons for each unique pick. It finishes the current job, honors pause and manual priorities, then checks unprocessed picks before the remaining queue. The existing retry policy applies. Changing the limit does not resubmit completed work.

## Ranking

Each snapshot has a score from 0 to 100. Novelty, growth and project health each contribute up to 15 points. Activity, documentation, utility, profile relevance and commercial signals each contribute up to 10. Community adds up to 5. Penalties can lower the result. The model does not assign this numeric score. See [scoring code](../src/scoring.rs) and [architecture](../ARCHITECTURE.md).
