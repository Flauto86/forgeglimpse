# Security and privacy

ForgeGlimpse is designed for a single user on a trusted computer. Keep port 17862 on loopback. The UI has no user authentication. Anyone with local access to the service can read collected data and change settings. Never expose it directly to the internet or mount a Docker socket into the app.

- Keep database backups, credentials, tokens, logs and private profiles out of Git. A profile export contains search terms. Some search terms are sent to the selected public platforms. Public listings may contain untrusted text and links.
- Ollama drafts use the configured local endpoint. Remote OpenAI-compatible analysis requires explicit file configuration. If enabled, project observations may be sent to that service. Telegram sends notifications through the Telegram API. Check privacy requirements before enabling either integration.
- Monitoring does not automatically execute downloaded projects. The optional manual `sandbox` command requires Docker and the pinned Alpine image specified in `src/sandbox.rs`. It runs shell input in a limited offline container. Only use it on a dedicated, disposable system with content you have reviewed. A container cannot guarantee complete isolation.
- Keep the database and credentials volumes together. Restrict access to backups. Use a dedicated native database role and an unprivileged OS account.

## Reporting a security problem

Use [GitHub private reporting](https://github.com/Flauto86/forgeglimpse/security/advisories/new) if available. If unavailable, open an issue requesting a private contact channel without disclosing the finding. Do not include personal data, credentials, dumps or sensitive reproduction details in a public issue. Include the affected version and operating system in the private report.
