# ForgeGlimpse

[Русская версия](README.ru.md) · [Download the beta](https://github.com/Flauto86/forgeglimpse/releases) · [Profile examples](examples/profiles) · [AGPL-3.0-only](LICENSE)

**Find emerging open-source projects and see what changed since your last scan.** ForgeGlimpse collects public activity, tracks snapshots in your own PostgreSQL database and explains its rankings. Follow an interest like music notation while keeping a separate view of discoveries outside your keywords.

![ForgeGlimpse setup with four starter profiles](docs/setup.png)

- **Discover** projects across GitHub, GitLab, Hugging Face, crates.io, PyPI, npm, Docker Hub and Hacker News. Codeberg, Reddit and RSS are optional.
- **Compare** projects, save a watchlist and inspect source links, growth, release activity, license information and risk signals.
- **Customize** searches in your browser. English and Russian controls, four starter profiles, JSON import and export, optional local and cloud models and Telegram digests.

## Choose a launch method

| Method | What you need |
| --- | --- |
| [Native application](#native-application) | A release archive and a PostgreSQL database. No Docker or Rust needed. |
| [Docker Compose](#docker-compose) | Docker with Compose v2. Includes PostgreSQL and builds the app from source. |

Both open at **[127.0.0.1:17862](http://127.0.0.1:17862)**. Use one installation at a time on this port. This is a single-user local app with no login. Keep it on loopback.

**Fresh installation only:** the launch commands below assume an empty database. If you have an existing database or Compose volumes, follow [Upgrading an existing installation (0017–0018)](#upgrading-an-existing-installation-00170018) before starting any new executable or container. Do not use these commands as an upgrade shortcut.

### Native application

1. Download and extract the [release](https://github.com/Flauto86/forgeglimpse/releases) for Windows x64, Linux x64 (GNU) or Apple silicon. Keep `config/` next to the executable. The archives are unsigned. Compare the archive's SHA-256 with `SHA256SUMS`.
2. Use a dedicated database on PostgreSQL 16. If needed, run these commands as a PostgreSQL administrator. Save the password you set.

```sh
createuser --pwprompt forgeglimpse
createdb --owner=forgeglimpse forgeglimpse
```

3. In the extracted directory, create a plain-text `.env` with the line below. Replace `YOUR_PASSWORD` with the URL-encoded password. The app applies migrations on startup.

```dotenv
DATABASE_URL=postgres://forgeglimpse:YOUR_PASSWORD@127.0.0.1:5432/forgeglimpse
```

4. From that directory run `.\forgeglimpse.exe serve` in PowerShell or `./forgeglimpse serve` in a Unix terminal. Open the local address above. Keep the terminal running during monitoring. Stop with Ctrl+C.

### Docker Compose

```sh
git clone https://github.com/Flauto86/forgeglimpse.git
cd forgeglimpse
docker compose up -d --build --wait
```

Alternatively, extract the GitHub source ZIP and run the last command inside its directory. The first build downloads Rust dependencies and can take several minutes. No token, `.env`, AI model or separate database installation is needed. Compose generates a random password and keeps it in a dedicated volume.

Use `docker compose ps` to check readiness or `docker compose logs --tail 60 app` for diagnostics. Stop with `docker compose stop` and resume with `docker compose start`. Preserve the `database`, `credentials` and `ai_state` volumes. Removing volumes deletes local state. Back up before upgrading.

## First search

1. Choose your language and interests. Clear all interests for global discovery only.
2. Pick sources and a mode. Standard scans every six hours by default. Economy scans every twelve hours with a smaller sample. Research requests more details. Business prioritizes commercial potential in the list. Local AI enables Ollama analysis.
3. Leave integrations disabled for your first scan. **Finish setup** starts the scheduler. Check the status panel for source errors. The first scan establishes a baseline. Growth needs later observations.

Choose **Add profile** in the wizard or Settings. Only the name and keywords are required. Try `Sheet music` and `musicxml, sheet music`. Under **Advanced settings**, you can edit the generated ID and add `optical music recognition` as a synonym and `course homework` as an exclusion. Save settings. Or use **Import JSON** with [starter.json](examples/profiles/starter.json). Matching IDs require confirmation. **Export JSON** includes all profile terms. Review them before sharing.

Saving a new or edited profile immediately checks the full catalog and queues a search across its enabled sources. Those services receive search terms derived from your profile. Select a profile in Settings to see its match count, last check and estimated next check. **Show projects** opens the filtered results. **Search now** checks this profile again. Results update automatically, including partial results when a source is unavailable.

### Search the full catalog

**Projects** searches every saved project before pagination. Try `audio rust`. Each word can match a different field, including the owner or URL, description, topics, dependencies, license, language, profile, release notes, archived documents, README or saved AI analysis. Matching fields appear in the results. Filters, sorting and comparisons work across pages.

### Daily recommendations

Open **Recommendations** for up to ten matches per Moscow calendar day, across all profiles or within one. The app saves the list when you open it. Each card shows why the project matched, possible uses, commercial hypotheses and checks for installation and integration. Rate it **Interested**, **Review later**, **Already using** or **Not a fit**. Marked projects stay out of new picks until you clear the mark. The date selector opens earlier lists with current reports. Lists and ratings stay in PostgreSQL. This view requires no AI account.

### GitHub growth

Open **Growth** for 7- and 30-day rankings by stars gained, percentage growth, commits and new pull requests. One shared selection of up to 50 unique repositories (optionally 100) shows each reason for inclusion. The continuous Ollama worker checks waiting picks after manual priorities, then automatically continues with the rest of the catalog. A separate queue updates activity counters within the available GitHub quota. See **Growth** for coverage and **Settings → Sources** for diagnostics and estimated retry times. [How measurements work](docs/configuration.md#github-growth).

### README archive and repository structure

Run `docker compose exec -T app /app/forgeglimpse documents` with the server running, or use `./forgeglimpse documents` for a native installation. Use `readmes` for a lighter pass. Run the command again after adding projects. The database queue survives restarts. Open a project to inspect saved versions and paths.

The library keeps earlier excerpts and expands entries cut at 3,500 characters. It uses HTTP validators where available and Git object IDs for supplementary files. Project cards and matching still use short excerpts. Each repository can contribute up to eight extra documents and three relevant source files, with a 512 KiB limit per text. Source files are displayed as text and never executed. The tree response is limited to 8 MiB. Paginated results cover the first page only. A partial inventory cannot establish that a feature is absent.

To customize path hints, create a local `config/path-signals.json` such as `{"storage":["sqlite","disk_io"]}` and restart the server. Local groups replace the defaults. Keep this file private. Paths suggest candidates for review and do not establish profile matches.

Profiles imported as JSON may include a `rules` array. For example, `[{"label":"Database backup","all":[["sqlite","postgres"],["backup"]],"none":["mock"],"adapt":false}]` requires a database term and a backup term. Use `adapt: true` for reusable components. Review the matched terms, source and license in the project view.

### Reviews and daily picks in beta.11

Each installation keeps its own profiles and ratings. On HTTP 429 the scanner pauses the affected host rather than immediately retrying. See Diagnostics for partial runs. Set `FORGEGLIMPSE_EXTERNAL_REVIEW=1` to skip scan-time analysis and embedding selection when another reviewer handles the queue. It does not turn off other AI tasks.

Run `forgeglimpse review-ru` in the same installation to count current Russian overviews, metadata-only results, eligible pending projects and exclusions. This makes no model request. Russian cards use current snapshots only. Read the original description and verify model claims yourself.

**Optional, may incur provider charges.** Only for catalogs you have verified contain public data. Assign a supported cloud model to Project analysis (OpenAI, OpenRouter, Anthropic or ChatGPT). `forgeglimpse review-ru --send-public 5` requests at most five eligible reviews, one project at a time. Sends name, source, description (1,200 characters), up to 3,200 characters of non-stale README, language and license, never profiles or ratings. Visibility flags are not proof of publicity. No local fallback. On failure the run stops; check provider usage before resuming because a response may have been billed but not saved. Rerun to skip current results, or append a project ID to start strictly after it. Use only one reviewer per installation.

Daily picks keep their saved order. Shared topics in the same profile adjust future ranking by at most three points after evidence, using up to 500 latest active Interested, Already using or Not a fit marks. Review later is neutral. Clearing a mark removes its effect. No cross-installation history.

### Alternatives and architecture in beta.10

Open **Alternatives** to review discovery tools and components. ForgeGlimpse indexes descriptions, topics, README files and guides in the background, then rotates public queries across enabled sources. Expand **Open source discovery and monitoring** to see gaps and retries or pause searches. Your personal profiles and watchlist are unchanged.

* Filter discoveries and changes over 7 or 30 days. The weekly list suggests up to five features to test. README claims need verification.
* Open **Compare measurements** to choose the same profiles and dates for both tools. ForgeGlimpse calculates local counts. Run the other tool separately and record the observed results and evidence. Leave unknown fields blank.
* Record decisions and reasons per project or feature. Use the bookmark for watchlist subscriptions.

Expand **Architecture analysis** on a project to inspect likely layers, entry points, dependencies and file relationships. Open a numbered reference to see the saved source lines. For GitHub use **Collect architecture files**, then **Refresh analysis** after collection. Active GitHub alternatives get priority automatically. Static analysis runs locally without Ollama or executing project code. Archived files can span revisions.

### Upgrading an existing installation (0017–0018)

**A maintenance outage is required. No rolling upgrade.** Migration 0018 changes the `project_sources` primary key; old writers use an incompatible conflict target. SQLx runs migrations when the application connects, including on CLI startup. Do not start a new version against an existing database alongside any old process. Do not use the fresh-install Compose command to upgrade in place.

The following procedure assumes a verified pre-upgrade migration ledger 1–16. If the actual version differs or any migration is incomplete, stop and establish a separate migration path. See the [Stage D rehearsal and detailed runbook](docs/reliability-stage-d.md) for evidence and recovery checks. Its synthetic timings are not production estimates.

1. Identify the actual database and running version, pin both old and new release artifacts, agree on a maintenance window and acceptable recovery time/data loss. Rehearse on an isolated representative restore; check space for the dump, restore, index rebuild and WAL, and establish lock/statement timeouts.
2. Freeze writes: stop the app, optional `ollama-batch`, schedulers, manual or external CLI jobs and any other writers; disable their automatic restart/reconnect, close incoming write traffic, and verify no unexpected sessions or open transactions. Leave PostgreSQL running.
3. Create a durable, protected `pg_dump -Fc` outside the source volume; record its SHA-256, migration ledger/checksums, key counts, sequences and integrity checks. Preserve configuration, roles/globals, credentials and `ai_state`/the matching encryption key separately; never expose secrets. Restore the dump into a separate empty, isolated database with `pg_restore --exit-on-error --single-transaction` and verify data, ledger, sequences and the old artifact. **Stop if restore or verification fails.**
4. Before migration capture a baseline of schema, ledger, data, profiles, keywords and queue state. Run the approved new artifact's `migrate` command once, with the exact verified target and no concurrent app/worker. Expect 0017/0018 schema changes, registry `subject` backfill, and profile/keyword synchronization. Verify ledger 1–18, unchanged earlier checksums, the four-column primary key and preservation of existing observations and history. Stop on errors, timeouts, unexpected data changes or unknown ledger state; do not retry blindly.
5. Capture a new baseline immediately before first `serve`. It is also a write boundary: rematching, local radar and queued workers can change state even when setup is incomplete, with no sources and AI/Telegram disabled. Rehearse and record an explicit allowlist of expected writes before this step, restrict external interactions, compare the post-start database and logs, and verify health, API, history, diagnostics and queues. Stop on unexplained changes, missing rows, errors, or unexpected external activity. Reopen normal traffic and enable new-version workers gradually only after the checks pass and the operator approves.
6. Rollback is not just an executable downgrade. If normal writes have not resumed and the operator has confirmed that only the expected, discardable migration/startup changes occurred, stop new writers, restore the verified pre-upgrade backup into a **separate** database, verify ledger 1–16 and the matching old artifact/key, then switch only after verification. Always keep the upgraded database intact. If startup changes are unexpected or normal writes have resumed, freeze writes, preserve post-upgrade state and explicitly decide whether a forward fix or a restore with accepted data loss/replay is appropriate. Never run old writers against ledger 1–18, narrow the primary key in place, or restore over the upgraded database.

Keep the single-user interface on loopback; it has no authentication. See [security and privacy](SECURITY.md).

### Historical beta.9 changes

In beta.9, migrations 0011–0013 ran on startup. The continuous worker automatically revisits missing parts of older local analyses when enough new evidence is available. Large archives can generate a backlog. Use **AI queue** to see the reason and pause or resume.

For upgrades to the current release, use the [existing installation procedure above](#upgrading-an-existing-installation-00170018), not the historical beta.9 behavior. Preserve the queue name and models to resume analysis. The optional `quality-repair catalog` command previews flagged jobs. Applying the plan requires a stopped worker and an explicit `--apply`.

### Continuous Ollama analysis

After a fresh installation or a completed and approved upgrade, to check new and updated projects, configure an installed local model in [config/settings.toml](config/settings.toml) and start `docker compose up -d --build ollama-batch` or `./forgeglimpse ollama-batch catalog --follow`. The optional worker checks for new projects every 15 seconds, including profile search results. It preserves progress, waits for new arrivals and uses only Ollama. Open **AI queue** to pause after the current project, resume, prioritize a project or profile and retry failed jobs. The panel also shows throughput and estimated time remaining. See [queue controls](docs/configuration.md#continuous-local-analysis) and the [local model comparison](docs/ollama-benchmark.md).

### AI connections

Open **AI connections** during setup or in Settings. Choose **Continue with ChatGPT** to authorize this installation through [Sign in with ChatGPT](https://developers.openai.com/siwc/token-sharing-open-source). Eligible requests use your ChatGPT plan or credit balance. You can [manage usage](https://chatgpt.com/settings/usage) in ChatGPT. No installed Codex client is required. OpenRouter also supports browser sign-in. Alternatively, connect a local Ollama installation, supply an OpenAI, OpenRouter or Claude API key, or use a compatible public HTTPS endpoint.

Choose a provider and model for each task in **Models by task** and save those choices separately. Profile drafts ask before each cloud request. Once confirmed, project analysis, commercial analysis and daily Telegram summaries can send project information automatically and incur charges. Leave a task at its default to keep its previous behavior. See [connection details](docs/configuration.md) and [storage precautions](SECURITY.md).

![Configuring the four tasks with a local model](docs/ai-en.png)

Saved settings override the corresponding TOML defaults in PostgreSQL. **Restore TOML defaults** replaces those overrides. Restart after changing files. See [configuration](docs/configuration.md) for field meanings, optional integrations and batch analysis.

## What to expect in the beta

Searches sample public APIs. Quotas, outages, renamed projects and missing metadata can affect coverage. Duplicate detection uses canonical links. Scores combine observed activity, quality, profile relevance and other signals. Inspect the underlying evidence before adopting a project. A risk flag alone cannot determine whether code is safe. Some server-generated explanations, AI reports and Telegram messages are in Russian. Date boundaries for digests use Europe/Moscow.

See [architecture and scoring (Russian)](ARCHITECTURE.md), [security and privacy](SECURITY.md) and [development](CONTRIBUTING.md). Licensed under the [GNU Affero General Public License v3.0 only](LICENSE).
