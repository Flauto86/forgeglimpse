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

### Optional drafts

The wizard and Settings both support manual entry without AI. **Add profile** requires only a name and keywords. Advanced options include an automatically assigned ID, editable search rules, priority, sources and scheduling.

For a cloud draft, choose **Create from a description**, select OpenAI or OpenRouter, enter your own API key and click **Connect**. The app checks the provider and lists candidate models. Actual access, pricing and structured output support depend on the selected model and account. Review the confirmation before sending. A failed request leaves the description available for editing. There is no automatic provider fallback.

The draft key stays in browser memory while connected and passes through the local server for each request. Disconnect, change the provider or complete a draft to clear the connection. This never enables recurring cloud analysis. The draft feature does not use the server's analysis key.

See [OpenAI structured outputs](https://developers.openai.com/api/docs/guides/structured-outputs/) and [OpenRouter structured outputs](https://openrouter.ai/docs/guides/features/structured-outputs).

Ollama profile drafting is independent of automatic analysis. Enter a short description, generate a draft, review its terms and save. If Docker cannot reach an Ollama instance bound to host loopback, try the native app. Keep Ollama private. Embeddings require a separate installed model specified in `llm.embedding_model`. Automatic analysis is disabled initially and limited to two projects per scan by default.

## Manual jobs

Run the following from the extracted directory. In PowerShell replace `./forgeglimpse` with `.\forgeglimpse.exe`. In Compose use `docker compose exec app /app/forgeglimpse` in its place.

```sh
./forgeglimpse health
./forgeglimpse scan
./forgeglimpse inspect rust-lang/rust
./forgeglimpse ollama-batch catalog
./forgeglimpse ollama-batch catalog --retry-failed
```

The manual scan starts immediately, even before setup. Run it when no other scan is active. The explicit batch command runs local analysis for the catalog as it existed when the job started, even if periodic AI is disabled. It can take a long time. Repeat with the same job name and model to resume. Use another name for a new snapshot. The retry flag requeues exhausted failures. Keep the app running for `health`.

## Ranking

Each snapshot has a score from 0 to 100. Novelty, growth and project health each contribute up to 15 points. Activity, documentation, utility, profile relevance and commercial signals each contribute up to 10. Community adds up to 5. Penalties can lower the result. The model does not assign this numeric score. See [scoring code](../src/scoring.rs) and [architecture](../ARCHITECTURE.md).
