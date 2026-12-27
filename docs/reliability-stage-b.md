# Этап B — контрольная точка и тестовый стенд

26.12.2026. Рабочая копия `E:\OpenScout\public`, HEAD `45c515cff45b06157031591c6eb72f8c04afc289`.
До изменений этапа B: `git diff --check` exit 0; 4 tracked edits (111 additions, 27 deletions), 4 untracked files. Git blob SHA-1 в порядке зафиксированных файлов (не SHA-256):
- src/scan.rs 4649619e0461e759132aa09c01341d3323ffcb0c
- src/scan/profiles.rs 191cb6d1c3e83bbb2338c27bc7413c529c2b2720
- src/store.rs 3e98aaacec9d10a7ebbc9d068a314a72c54d8bc7
- src/web/diagnostics.rs f5343516aa458f2bf3e989d0e38665f975b0a44b
- docs/reliability-stage-a.md 4849fd2a30505468381368c148528e5f10b506c1
- migrations/0017_scan_attempt_errors.sql 070b957e83af85cb463cf85810daf0a29715608d
- src/scan/reliability_tests.rs 00320063e1dadb3e780740ddfb2fba82a3c77755
- tests/reliability.rs 4a8303ba67ce4e9a00c2a725345d1c6705d34a84

A: 140 passed, 0 failed, 2 ignored. Сборка/Clippy и cleanup подтверждены. Не сбрасывать эти изменения.

## B07: план воспроизводимого изолированного стенда
Базовые образы проверены локальным docker inspect: Rust `rust@sha256:e7e97f5b70b6b2ddad4aa07a235d2cf56863618ea254483aebf9e93fbac6f3bc`, Postgres `postgres@sha256:57c72fd2a128e416c7fcc499958864df5301e940bca0a56f58fddf30ffc07777`.
Подготовительный образ содержит только Cargo.toml/Cargo.lock из публичного закреплённого коммита, официальный Clippy/rustfmt, зависимости cargo fetch --locked. Docker build получает отдельную временную папку из git archive с двумя публичными файлами и тестовым Dockerfile, НЕ контекст рабочего репозитория. Во время тестов Postgres создаётся с --network none, без publish/проектных томов; Rust использует только его общую loopback network namespace. В Rust монтируются read-only только src/tests/migrations/web/Cargo.toml/Cargo.lock/build.rs; синтетическая проверочная БД, публичные defaults из pinned commit отдельно — не рабочие config/.env.
LLM, Telegram, sandbox и сетевой сбор не запускаются; Cargo offline и ignored tests отдельно. Созданные контейнеры очистить по точным ID с имеющимся согласованием, затем сверить отсутствие. Тестовый кеш-образ отдельный, не production.
Фактический стенд подтверждён: отдельный кеш-образ `forgeglimpse-reliability:stage-b-261226`, image ID `sha256:71039c3e4e15eb55c04b39010d7bd4a9973beef6b26df78e5f8595099cf77afa`, label `isolated-reliability-test-only`. PostgreSQL `fg-stage-b-pg-261226` ID `5dbd0832763af453ec59deaab6232b77b4da870d44a74faf9231b28cdcaf93b2`, NetworkMode none, PortBindings {}, tmpfs `/var/lib/postgresql/data`; `pg_isready` 127.0.0.1 подтверждён. Rust `fg-stage-b-rust-261226` ID `978bce5bc66fa34907ac0c5c7b60d81e6c41e63a9abdc6edddb31a66769a97e5`, NetworkMode container:<PG ID>, PortBindings {}, семь bind mounts RW=false; rustc 1.100.1, Clippy 0.1.100. DATABASE_URL только изолированная loopback БД fg_stage_b, CARGO_NET_OFFLINE=true; внешняя сеть отсутствует. Runbook: `tools/reliability/README.md`; Dockerfile: `tools/reliability/Dockerfile`. Независимое ревью B07 подтвердила изоляцию и выявило недостающие fail-closed guards. Добавлены и проверены проверки ROOT/HEAD, hashes двух Cargo manifests, ID и label кеш-образа, ID/name/label/network/port bindings/tmpfs контейнеров и семь RO-mounts; проверочная команда exit 0, All B07 guards passed. Повторная сборка образа бит-в-бит не доказывалась.

## B01: targeted partial search
- RED 1: targeted_partial_preserves_evidence_without_checkpoint — на старой логике полезное evidence и ошибка сохранены, но checkpoint появился (1 вместо 0). Exit 101. Отдельный тестовый seam использует синтетические источники, не сеть.
- GREEN 1: полный успех источника отделён от любого успеха; candidate checkpoints привязаны к фактически сохранённым наблюдениям, актуальной попытке, настройкам и ключу очереди. Использован общий transactional helper commit_checkpoints_for; periodic path сохранён. Целевой тест прошёл.
- Дополнительный RED независимого ревью: targeted_adapter_build_failure_preserves_other_source — создание одного адаптера обрывало сбор до persist, evidence другого источника 0 вместо 1, exit 101 (8 pass, 1 fail). GREEN: локализовать ошибку инициализации источника, фиксировать безопасный диагностический текст без настроек, продолжать сбор остальных источников; ошибки записи в БД не подавлять.
- 9 новых тестов: partial evidence/no checkpoint, последующий чистый запрос без дубликата проекта, invalid evidence, clean empty, all failed, replaced queue key, persistence failure, mixed complete/partial, adapter build failure.
- `cargo test --offline --locked --lib scan::reliability_tests -- --nocapture`: 13 passed, 0 failed, exit 0. Это проверка целевой логики сбора/сохранения, не отдельный полноценный end-to-end сценарий process_next; живые интеграции намеренно не используются.
- Новых миграций в B нет. Изменения A не сброшены.

## Контрольная точка B
HEAD неизменён; `git diff --check` exit 0; 4 tracked files changed (147 additions, 48 deletions относительно HEAD); остальные изменения — ожидаемые untracked A/B. Git blob SHA-1:
- src/scan.rs 98fcc4ffb90710b340cd124f1dba9648738d7461
- src/scan/profiles.rs a452d393fc657e18368404f4d497681bf5dc9bf5
- src/store.rs 3e98aaacec9d10a7ebbc9d068a314a72c54d8bc7
- src/web/diagnostics.rs f5343516aa458f2bf3e989d0e38665f975b0a44b
- docs/reliability-stage-a.md 4849fd2a30505468381368c148528e5f10b506c1
- migrations/0017_scan_attempt_errors.sql 070b957e83af85cb463cf85810daf0a29715608d
- src/scan/reliability_tests.rs 499b1f498c4868243ea438e7435d605e37719f7b
- tests/reliability.rs 4a8303ba67ce4e9a00c2a725345d1c6705d34a84
- tools/reliability/Dockerfile e89eba9e81414b62c90fede6bd5d4c97389a495f
- tools/reliability/README.md 2f9fdc72db62bb15db04ddf6d334449263d770ae

## Финальная проверка
Полный набор `cargo test --offline --locked --no-fail-fast -- --format terse` завершён exit 0: 149 passed (123 unit + 26 integration), 0 failed, 2 ignored (опциональный локальный Ollama, живые публичные API), 20 групп результатов; полный журнал 127 строк проверен. Все 9 новых B-регрессий прошли. `cargo build --offline --locked` и `cargo clippy --offline --locked --all-targets -- -D warnings` выполнены последовательно, exit 0. `git diff --check` exit 0. Cleanup завершён: docker stop двух согласованных точных ID (Rust, затем PostgreSQL) exit 0; `docker container ls -a` с фильтрами двух ID вернул пустой список, отдельный кеш-образ сохранил ID sha256:71039c3e4e15eb55c04b39010d7bd4a9973beef6b26df78e5f8595099cf77afa. Финальные git diff --check и git status подтвердили ожидаемое рабочее дерево. Рабочая БД, production, секреты, другие проекты не затронуты; деплоя, коммита/push нет.

## Следующий этап (не начат)
1. B02: доказать/опровергнуть несогласованность актуальности оценки и evidence; отдельно score_as_of и evidence_as_of, не переписывать исторические snapshot. Синтетические replay/late-arrival fixtures, RED→GREEN при дефекте.
2. B06: проверить происхождение/качество данных, null vs zero, coverage, aliases, timestamps; фиксировать фактические дефекты, тестировать пропуски и конфликтующие источники.
3. C01: после подтверждения семантики B02/B06 показать в UX «Почему показано?» факторы оценки, свежесть, источники и качество. Не выдавать отсутствие evidence за ноль или уверенность; проверка интерфейса на синтетическом наборе. Без production и внешних интеграций.
