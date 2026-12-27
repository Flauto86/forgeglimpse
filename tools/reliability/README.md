# Изолированный стенд ForgeGlimpse — B07

Назначение: локальные offline-регрессии Rust/SQLx на синтетической PostgreSQL. Никогда не подключать production database, рабочие volumes, Docker socket, .env или приватный config. Выполнять в проверенной рабочей копии public. Основные команды и реальная изоляция проверены в Windows Docker Desktop / Git Bash; дополнительные fail-closed проверки добавлены по ревью (проверять на своей среде); при другой ОС адаптировать путь и проверять результат. Контейнеры с уникальными тестовыми именами; не заменять существующие.

## 1. Подготовить кеш-образ (один раз на lockfile)
```bash
# Выполнять блоки в одном отдельном Bash с остановкой при ошибке.
set -euo pipefail
ROOT=$(git rev-parse --show-toplevel)
test "$ROOT" = "E:/OpenScout/public"
BASE=45c515cff45b06157031591c6eb72f8c04afc289
test "$(git rev-parse HEAD)" = "$BASE"
test "$(git hash-object Cargo.toml)" = "$(git rev-parse "$BASE:Cargo.toml")"
test "$(git hash-object Cargo.lock)" = "$(git rev-parse "$BASE:Cargo.lock")"
docker image inspect rust:slim-bookworm postgres:16.14-alpine --format '{{.Id}} {{json .RepoDigests}}'
# Новый build — только если tag не существует. Иначе не изменять образ, перейти к проверенному reuse ниже.
if docker image inspect forgeglimpse-reliability:stage-b-261226 >/dev/null 2>&1; then
  printf 'Existing test image: verify reuse before starting containers\n'
  exit 1
fi
stage=$(mktemp -d)
git archive 45c515cff45b06157031591c6eb72f8c04afc289 Cargo.toml Cargo.lock | tar -x -C "$stage"
cp tools/reliability/Dockerfile "$stage/Dockerfile"
docker build --pull=false --tag forgeglimpse-reliability:stage-b-261226 "$(cygpath -w "$stage")"
IMAGE_ID=$(docker image inspect forgeglimpse-reliability:stage-b-261226 --format '{{.Id}}')
test "$(docker image inspect "$IMAGE_ID" --format '{{index .Config.Labels "org.forgeglimpse.purpose"}}')" = isolated-reliability-test-only
# Для повторного использования ранее проверенного образа (после тех же проверок ROOT/HEAD/манифестов) отдельно задать:
# IMAGE_ID=sha256:71039c3e4e15eb55c04b39010d7bd4a9973beef6b26df78e5f8595099cf77afa
# test "$(docker image inspect forgeglimpse-reliability:stage-b-261226 --format '{{.Id}}')" = "$IMAGE_ID"
# test "$(docker image inspect "$IMAGE_ID" --format '{{index .Config.Labels "org.forgeglimpse.purpose"}}')" = isolated-reliability-test-only
```
Удостовериться в том, что build-контекст содержит только эти три файла и Cargo.lock соответствует текущей рабочей копии. Этот этап скачивает только официальные компоненты и закреплённые публичные пакеты. Сетевые интеграции приложения не запускаются. При изменениях lockfile подготовить новый тестовый образ отдельно; не перезаписывать неизвестный образ. Для нового проекта не переносить этот конкретный commit и имена механически.

## 2. Запустить PostgreSQL отдельно
```bash
PG_ID=$(docker run --pull=never --rm -d --name fg-stage-b-pg-261226 \
  --label org.forgeglimpse.purpose=reliability-stage-b \
  --network none --tmpfs /var/lib/postgresql/data \
  --env POSTGRES_HOST_AUTH_METHOD=trust --env POSTGRES_DB=fg_stage_b \
  sha256:57c72fd2a128e416c7fcc499958864df5301e940bca0a56f58fddf30ffc07777)
[[ "$PG_ID" =~ ^[0-9a-f]{64}$ ]]
```
Сохранить возвращённый точный ID как PG_ID. Trust допустим только в отдельном network none namespace на синтетической БД; ни одного порт-маппинга. Сверить:
```bash
test "$(docker inspect --format '{{.Name}} {{index .Config.Labels "org.forgeglimpse.purpose"}} {{.HostConfig.NetworkMode}} {{json .HostConfig.PortBindings}} {{json .HostConfig.Tmpfs}}' "$PG_ID")" = '/fg-stage-b-pg-261226 reliability-stage-b none {} {"/var/lib/postgresql/data":""}'
ready=0
for i in $(seq 1 30); do
  if docker exec "$PG_ID" pg_isready -h 127.0.0.1 -U postgres -d fg_stage_b; then ready=1; break; fi
  sleep 1
done
test "$ready" = 1
```

## 3. Rust использует только loopback этой PostgreSQL
ROOT, IMAGE_ID и PG_ID должны быть уже получены и проверены в предыдущих блоках. Не продолжать после любой ошибки.
```bash
RUST_ID=$(docker run --pull=never --rm -d --name fg-stage-b-rust-261226 \
  --label org.forgeglimpse.purpose=reliability-stage-b --network "container:$PG_ID" \
  --mount "type=bind,source=$ROOT/src,target=/work/src,readonly" \
  --mount "type=bind,source=$ROOT/tests,target=/work/tests,readonly" \
  --mount "type=bind,source=$ROOT/migrations,target=/work/migrations,readonly" \
  --mount "type=bind,source=$ROOT/web,target=/work/web,readonly" \
  --mount "type=bind,source=$ROOT/Cargo.toml,target=/work/Cargo.toml,readonly" \
  --mount "type=bind,source=$ROOT/Cargo.lock,target=/work/Cargo.lock,readonly" \
  --mount "type=bind,source=$ROOT/build.rs,target=/work/build.rs,readonly" \
  --env DATABASE_URL=postgres://postgres@127.0.0.1:5432/fg_stage_b \
  --env CARGO_NET_OFFLINE=true --env FORGEGLIMPSE_STATE_DIR=/tmp/fg-stage-b-state \
  --workdir /work "$IMAGE_ID" sleep infinity)
[[ "$RUST_ID" =~ ^[0-9a-f]{64}$ ]]
test "$(docker inspect --format '{{.Name}} {{index .Config.Labels "org.forgeglimpse.purpose"}} {{.HostConfig.NetworkMode}} {{json .HostConfig.PortBindings}} {{len .Mounts}}' "$RUST_ID")" = "/fg-stage-b-rust-261226 reliability-stage-b container:$PG_ID {} 7"
test "$(docker inspect --format '{{range .Mounts}}{{.RW}} {{end}}' "$RUST_ID")" = 'false false false false false false false '
docker inspect --format '{{range .Mounts}}{{.Destination}}:RW={{.RW}} {{end}}' "$RUST_ID"
docker exec "$RUST_ID" rustc --version
docker exec "$RUST_ID" cargo clippy --version
```
Сохранить возвращённый RUST_ID, проверить NetworkMode container:<PG_ID>, PortBindings {}, все mounts RW=false; rustc --version/cargo clippy --version внутри. Если нужен тестовый config для существующих тестов, получить только committed defaults из публичной ревизии после проверки их хешей; не монтировать реальные конфиги.
```bash
test "$(git rev-parse 45c515cff45b06157031591c6eb72f8c04afc289:config/settings.toml)" = 17938195d8b542726afb687a220d501fe417ef20 &&
test "$(git rev-parse 45c515cff45b06157031591c6eb72f8c04afc289:config/profiles.toml)" = ab8c4eb693027aa1a663b96e6c081e584fe485cd &&
git archive 45c515cff45b06157031591c6eb72f8c04afc289 config/settings.toml config/profiles.toml | MSYS_NO_PATHCONV=1 docker exec -i "$RUST_ID" tar -x -C /work
```
Defaults проверены как публичные, без непустых ключей, LLM/Telegram disabled. Для новых регрессий предпочтительнее встроенная синтетическая Config и collector fixtures, а не Config::load.

## 4. Проверка и отчёт
```bash
docker exec "$RUST_ID" cargo test --offline --locked --lib targeted_partial_preserves_evidence_without_checkpoint -- --nocapture
docker exec "$RUST_ID" cargo test --offline --locked --no-fail-fast -- --format terse
docker exec "$RUST_ID" cargo build --offline --locked
docker exec "$RUST_ID" cargo clippy --offline --locked --all-targets -- -D warnings
git diff --check
```
Запускать последовательно, не конкурировать за Cargo cache. Первый тест для B01; для других этапов выбрать узкий regression filter. Не запускать ignored/live API и Ollama из этого стенда. Отдельно фиксировать ошибки среды, реальные RED, GREEN и skipped. Сеть отсутствует, поэтому случайный live API вызов не должен стать внешним действием.

## 5. Очистка
Только созданные конкретные RUST_ID и PG_ID, после штатного подтверждения Hermes при необходимости: проверить имена/label, остановить Rust первым, затем PostgreSQL, оба с --rm. Проверить список по точным именам. Не использовать prune, не останавливать другие контейнеры, не удалять рабочие тома и образы. Тестовый кеш-образ можно оставить для повторов B07. При обрыве сначала проверить фактическое состояние (inspect/list/журнал), не повторять запуск вслепую.

Доказательства этого стенда — docs/reliability-stage-b.md. Никакой production deployment этой процедурой не выполняется.