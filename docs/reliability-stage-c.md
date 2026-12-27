# Этап C — актуальность, качество и объяснимость OpenScout / ForgeGlimpse

27.12.2026. Рабочая копия E:\OpenScout\public. HEAD: 45c515cff45b06157031591c6eb72f8c04afc289.
Согласован порядок B02 → B06 → C01. Рабочая БД, production, секреты и другие проекты вне области работы.

## Исходная контрольная точка
A/B07/B01 завершены: 149 passed, 0 failed, 2 ignored (Ollama, живые API). Перед изменениями C Git HEAD, status, diff-check и все десять Git blob SHA-1 совпали с docs/reliability-stage-b.md; изменённое дерево A/B сохранено.

## Изолированный стенд
Использовано B07 runbook tools/reliability/README.md без пересборки кеш-образа.
- Кеш: forgeglimpse-reliability:stage-b-261226, ID sha256:71039c3e4e15eb55c04b39010d7bd4a9973beef6b26df78e5f8595099cf77afa, label isolated-reliability-test-only.
- PG: fg-stage-c-pg-271226, ID 501f42fe28d5950232ff568c112398680ae6c70b8c53e3b7c2f157bf1982299b, network none, без ports, tmpfs, pg_isready подтверждён.
- Rust: fg-stage-c-rust-271226, ID 5d00b2ce72e5689994b6db1e24212c7017cbe2f88fc6e731c24bfa65e6dd69f0, shared namespace только PG, без ports, 7 RO mounts, Rust 1.100.1/Clippy 0.1.100. Синтетическая loopback БД fg_stage_c; Cargo offline.
- Public defaults из pinned HEAD; хеши settings 17938195d8b542726afb687a220d501fe417ef20, profiles ab8c4eb693027aa1a663b96e6c081e584fe485cd. Внешние интеграции выключены; приватные config/.env не использованы. Все fail-closed guards exit 0.
- Диск: до сборки E:404G, C:14G; после части сборки C:11G. Контроль места продолжить. Cleanup пока не выполнен.

## B02 — завершён
1. RED: b02_late_observation_uses_relative_history_window: 37-дневная база 10 stars, 30-дневное наблюдение 15 stars, ожидаемый growth_7d=5, фактический null.
2. RED: b02_late_observation_does_not_inherit_future_details: позднее обработанное наблюдение унаследовало head_sha из будущей подробной проверки.
Реальный cargo test --offline --locked --test reliability b02_ -- --nocapture: 0 passed, 2 failed, exit 101 после успешной сборки; сбои именно на проверяемых утверждениях. Причина: store::record выбирал историю относительно now() без верхней границы. Внесена минимальная SQL-правка относительно r.fetched_at (strict earlier, последующие данные исключены). GREEN повторного прогона: 2 passed, 0 failed; 0.43 s.
3. RED: readmes::tests::b02_readme_refresh_recalculates_score_without_profile_change, текущий README сохранился, docs points 0 вместо 3; 0 passed, 1 failed, exit 101 после успешной сборки. В src/store.rs rematch_readme запускает пересчёт уже оценённых карточек или карточек с правилами профиля; single-card rematch не пропускает изменение README при неизменном matches. Общий rematch без целевого id сохраняет прежний skip. GREEN: 7 README unit + 8 integration reliability tests, все 15 passed, 0 failed, 0 ignored; exit 0. Историческая оценка не изменена.

4. Новый контракт дат: b02_score_and_evidence_dates_distinguish_calculation_from_observation RED (null вместо даты основного наблюдения), exit 101; затем score_as_of (расчёт) и evidence_as_of (основное наблюдение) записываются при record и rematch. Legacy исторические score не переписываются. GREEN: 9 integration reliability + 7 README unit, 16 passed, 0 failed, exit 0. Повтор run неизменяем; README rescore сохраняет дату основного наблюдения и отдельную дату README.
5. Независимое review B02 deleg_2d1c5d5d подтвердило основные правки и выявило 3 кандидата: future README cache, future sandbox result, stale README при rematch; статические гипотезы проверяются отдельными синтетическими тестами. Временная семантика mentions/sources относится к B06. Три кандидата воспроизведены: 3 passed, 3 failed, exit 101; late score получил docs=3 вместо 0, late snapshot получил future sandbox, rematch получил docs=3 вместо 0 из stale README. Исправления: проверка readme_as_of<=fetched_at, исключение stale и unknown-date cache; sandbox created_at<=fetched_at с отдельным sandbox_as_of; при rematch stale README удаляется из локального расчётного представления, сохраняя отображаемый архивный текст. После обрыва транспорта проверены фактические diff, точные ID/guards, pg_isready, docker top и место (C:15G); правки не повторялись. GREEN: 12 integration reliability + 7 README unit, 19 passed, 0 failed, exit 0. B02: 6 исправленных дефектов, один новый контракт дат, 7 новых регрессий. Независимое ревью завершено; все три его B02 замечания закрыты тестами.

## B06 — завершён
Первый RED: unit 1 passed, 2 failed (canonical alias сравнивался сам с собой, несовместимые registry/package counters вычитались), integration 0 passed, 2 failed (выбраны 7 вместо свежих 70 downloads; позднее наблюдение получило future RSS). Оба exit 101 после успешной сборки. Контракт null ≠ наблюдённый 0 прошёл без правки. Два дополнительных RED: rolling-window npm и собственный интервал счётчика; proc_a7891cc9a14d, 1 passed, 4 failed, exit 101 после успешной сборки. Исправления первого прохода: canonical self-match; отдельные source/subject/evidence/as_of и окно измерения, cumulative only и фактический интервал; свежая валидная запись auxiliary; relative 30d coverage плюс доказанные строки текущего batch (latest-only storage не восстанавливает полную историю). Legacy merged без даты/subject остаётся unknown, формула начисления не менялась. GREEN proc_dd5732908f42: 16 scoring unit, 14 reliability integration, 1 history integration; 31 passed, 0 failed, exit 0. Все 6 подтверждённых RED закрыты первым проходом, известный ноль не смешан с unknown. Независимое ревью deleg_2b5a7802 завершено. Все 5 замечаний воспроизведены proc_c020069189bf (5 unit passed/2 failed; 2 integration passed/3 failed, оба exit101): нормальный same-batch auxiliary позже primary терялся, nearest baseline мог быть несовместимым, primary batch tie расходился с evidence, общая ссылка поиска склеивала два пакета, future peer давал ложный дубликат. Дополнительно proc_5cb58c7ad809 подтвердил RED ключа checkpoint: одна строка ошибочно подтверждала два пакета. Исправления: batch_as_of отдельно от fetched_at, actual counter-compatible baseline, равная дата first-wins при одинаковом приоритете, cutoff novelty; новая миграция 0018_source_evidence_subject.sql расширяет ключ project_sources субъектом registry, сохраняет точный URL и старые строки; тот же ключ в retained/commit checkpoint. Миграция проверена только в изолированных БД, включая отдельный тест на временной таблице старого формата с 3 синтетическими строками и сравнением содержимого до/после. Старые writers несовместимы с новым PK: перед будущим развёртыванием нужна отдельная согласованная остановка писателей, резервная копия и миграционный preflight; production не трогали. Потерянные исторические строки не реконструируются, coverage остаётся нижней границей. GREEN proc_459165175089: 18 scoring + 14 scanner reliability + 18 integration reliability + 1 history = 51 passed, 0 failed, exit 0. B06: 12 дефектов RED→GREEN, 2 дополнительные проверки контрактов (known zero и сохранность legacy rows), 14 новых тестов. Diff-check чист, C:15G/E:404G.

## C01 — завершён
Backend RED proc_971a437d25d9: 0 passed, 2 failed, exit 101 после сборки; отсутствовали category_reason и evidence_details. Добавлены из фактической ветви классификации и входа scoring; формулы и исторические score не изменены. GREEN proc_69074c6c25cf: все 20 scoring unit passed. UI RED proc_88a9b437458a: 3 WebKit-сценария загрузили карточку, но не нашли секцию explanation. Добавлен блок «Почему показано?» (сохранённые баллы, штрафы, причины, дата расчёта и наблюдения, отличие нулевого прироста от отсутствия сопоставимых данных, источники оценки отдельно от поздних строк, legacy unknown и stale), история сохраняет основание категории. GREEN proc_bb2625d24a2e: node --check и 3 реальных WebKit-сценария 390×844/1280×900 passed; только fixture/локальные assets, ни одного внешнего запроса. API-контракт proc_ff6f4ecf3819: 1 passed, exit0, настоящий локальный API с отдельной тестовой БД подтвердил replay, historical score и отличие от latest sources; legacy не дополняется выдуманными полями. Независимое ревью deleg_2f12a669 завершено: пограничные формулировка лицензии, лишний null, legacy без metrics; добавлены 4 браузерных сценария (включая длинный subject и unsafe link), RED proc_c6bcfbcc1e21: 4 passed, 3 failed, exit1; license wording, literal null, legacy missing metrics подтверждены; длинный небезопасный subject/unsafe link уже безопасен и не вызывает горизонтального переполнения. Исправлены точная формулировка license identifier вне deny-list (условия не проверены), условное присоединение ссылки без null, fallback m=s.metrics||{} без выдумывания данных. Расширенный GREEN proc_6c265c62e7c2: node --check и все 7 сценариев WebKit passed, exit0, 390×844/1280×900, без внешних запросов и переполнения; 3 исходных случая, 3 дополнительных RED→GREEN, один контракт безопасного длинного текста. C01 завершён с независимым ревью, добавлены 3 Rust-теста и 7 браузерных сценариев. Реальный production и физические устройства не тестировались.

## Финальная проверка
Полный прогон proc_103c052ea2b1 cargo test --offline --locked --no-fail-fast -- --format terse, полный журнал 127 строк, exit 0: 173 passed (134 unit + 39 integration), 0 failed, 2 штатно ignored (opt-in local Ollama, live public registry/repository APIs). Добавлены 24 Rust-теста относительно этапа B, 7 браузерных сценариев прошли отдельно. HEAD 45c515cff45b06157031591c6eb72f8c04afc289, git diff --check чист, только ожидаемые файлы A/B/C. Сборка cargo build --offline --locked и строгий cargo clippy --offline --locked --all-targets -- -D warnings завершились последовательно в proc_238f2a31aabb, exit 0. Два созданных для C контейнера fg-stage-c-rust-271226 (5d00b2ce72e5689994b6db1e24212c7017cbe2f88fc6e731c24bfa65e6dd69f0) и fg-stage-c-pg-271226 (501f42fe28d5950232ff568c112398680ae6c70b8c53e3b7c2f157bf1982299b) перед остановкой проверены по точным ID, метке reliability-stage-c, AutoRemove=true, сети none у PostgreSQL и namespace PostgreSQL у Rust. Остановка обоих exit 0; запросы docker ps -a по обоим полным ID пусты. Кеш-образ forgeglimpse-reliability:stage-b-261226 сохранён: sha256:71039c3e4e15eb55c04b39010d7bd4a9973beef6b26df78e5f8595099cf77afa. Свободно C:15 ГБ, E:404 ГБ. HEAD неизменен, git diff --check exit 0; статус только ожидаемых 20 файлов A/B/C. Рабочая БД, production, секреты и другие проекты не затронуты; коммит, push, деплой и prune не выполнялись.

## Ограничения и следующий шаг
- Реальные публичные API и Ollama остались штатно ignored; браузерные проверки используют синтетические fixture, не production и не физические устройства.
- Исторические score не переписываются, неизвестные даты не выдумываются; покрытие источников по latest-only истории является нижней границей, потерянные старые строки не восстановлены.
- Миграция 0018 проверена изолированно, но несовместима со старыми writer-версиями ON CONFLICT. Перед применением в рабочей среде необходимы отдельно согласованные backup/preflight, остановка старых writers, согласованная миграция и запуск новой версии с контролируемым smoke-тестом. Не выполнять без разрешения.
- Этап B02 → B06 → C01 завершён; следующие изменения и rollout только по новому согласованию.

## Контрольная точка файлов (Git blob SHA-1, без staging)
```
090a9a050e129d6e5fd581b8cf7c4f07d611d98c src/readmes/tests.rs
3546928a4eabbe919ad53d13131a91acbb0f1cbe src/scan.rs
a452d393fc657e18368404f4d497681bf5dc9bf5 src/scan/profiles.rs
d122eaa5e9784a741eec662e30b78ba0f2ef5690 src/scoring.rs
b1df0898c8bbed6c840f635564f4c068964cfc85 src/scoring/history.rs
72580a50bfd6f2dda3fd5eeddc4bbc401093149b src/scoring/novelty.rs
1b2cd28738d091b0d5b025f03c004d5cd8ce2ba9 src/scoring/tests.rs
d273eee078aa9bc53cf782de5f7d4a95724787d8 src/store.rs
f5343516aa458f2bf3e989d0e38665f975b0a44b src/web/diagnostics.rs
d91623a389ddd8ea86aa999c1b02cc418eae8cb7 web/app.js
4849fd2a30505468381368c148528e5f10b506c1 docs/reliability-stage-a.md
79b4ef956a398fd0371e9cf41967eae5ee2bf228 docs/reliability-stage-b.md
070b957e83af85cb463cf85810daf0a29715608d migrations/0017_scan_attempt_errors.sql
eea33e51a0cf51768fb96a088aab74861c007c59 migrations/0018_source_evidence_subject.sql
a1e8d7fa477e5cf1535f498eec9b533dc582c5b3 src/scan/reliability_tests.rs
4441b10db917c321c85bcf2e18828a4a1d966788 tests/reliability.rs
e89eba9e81414b62c90fede6bd5d4c97389a495f tools/reliability/Dockerfile
2f9fdc72db62bb15db04ddf6d334449263d770ae tools/reliability/README.md
e9dbdd7fe3ed83d71026694bcfa7cc3230367543 tools/reliability/c01_ui.py
```
Отчёт C хешируется после последней записи отдельно, не включает собственный хеш.
