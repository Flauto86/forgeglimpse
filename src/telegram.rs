use crate::{config::Config, model::RawProject, store};
use anyhow::{Context, Result, bail, ensure};
use chrono::{Datelike, Timelike, Utc};
use serde_json::{Value, json};
use sqlx::{PgPool, types::Json};
use std::time::Duration;

fn value(v: &Value) -> String {
    match v {
        Value::Null => "—".into(),
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(value).collect::<Vec<_>>().join(", "),
        _ => v.to_string(),
    }
}
fn brief(v: &Value) -> String {
    value(v).chars().take(370).collect()
}
pub fn card(r: &RawProject, s: &Value, profiles: &[String]) -> String {
    let d = &r.data;
    let m = &s["metrics"];
    format!(
        "{} · {} · {} дн.\n{} · {} · ★ {} · за 7 дн. {}\nКоммит {} · активных авторов {} · релиз {}\n{}/100 · {}\nОписание из источника: {}\nПочему важно: {}\nНовизна: {}\nПольза: {}\nКоммерческая гипотеза: {}\nРиски: {}\nПрофили: {}\nПроверить: {}\n{}\nДанные от {}",
        r.name,
        r.source,
        value(&m["age_days"]),
        value(&d["language"]),
        value(&d["license"]),
        value(&d["stars"]),
        value(&m["growth_7d"]),
        value(&d["last_commit_at"]),
        value(&d["active_contributors"]),
        value(&d["release"]),
        s["total"],
        value(&s["category"]),
        brief(&d["description"]),
        brief(&s["reasons"]),
        brief(&s["novelty"]),
        brief(&s["utility"]),
        brief(&s["commercial"]),
        brief(&s["risks"]),
        profiles.join(", "),
        brief(&s["checks"]),
        r.url,
        r.fetched_at
    )
}
async fn list(db: &PgPool, cmd: &str, arg: &str, tags: &[String], min: i64) -> Result<String> {
    let rows=sqlx::query_as::<_,(String,String,Value)>("SELECT name,url,score FROM projects WHERE
 (cardinality($3::text[])=0 OR matches && $3) AND (score->>'total')::bigint >= $4 AND
 ($4=0 OR score->>'category' NOT IN ('дубликат','заброшенный','не подходит','небезопасный','хайп без подтверждённой ценности')) AND
 CASE $1::text WHEN '/today' THEN (first_seen AT TIME ZONE 'Europe/Moscow')::date=(now() AT TIME ZONE 'Europe/Moscow')::date
 WHEN '/week' THEN first_seen>=now()-interval '7 days'
 WHEN '/profile' THEN $2=ANY(matches)
 WHEN '/commercial' THEN score->>'category'='коммерчески интересный'
 WHEN '/security' THEN jsonb_array_length(coalesce(current_data->'data'->'findings','[]'))>0
 WHEN '/search' THEN strpos(lower(name || ' ' || coalesce(current_data->'data'->>'description','')),lower($2))>0
 ELSE false END ORDER BY (score->>'total')::int DESC, last_seen DESC LIMIT 8")
 .bind(cmd).bind(arg).bind(tags).bind(min).fetch_all(db).await?;
    Ok(rows
        .into_iter()
        .map(|(name, url, s)| {
            format!(
                "{} · {}/100 · {}\n{}\n{}",
                name,
                s["total"],
                value(&s["category"]),
                brief(&s["reasons"]),
                url
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n"))
}
pub async fn command(db: &PgPool, c: &Config, text: &str) -> Result<String> {
    let (cmd, arg) = text
        .trim()
        .split_once(char::is_whitespace)
        .unwrap_or((text.trim(), ""));
    let arg = arg.trim();
    let cmd = cmd.split('@').next().unwrap_or(cmd);
    let out = match cmd {
        "/watch" | "/unwatch" | "/inspect" => {
            let Ok(key) = store::repo(arg) else {
                return Ok("Укажите owner/repo".into());
            };
            if cmd == "/inspect" {
                crate::scan::run(
                    db,
                    c,
                    &format!("inspect-{}-{}", key, Utc::now().timestamp() / 300),
                    Some(arg),
                )
                .await?;
                let (Json(r), score, p) =
                    sqlx::query_as::<_, (Json<RawProject>, Value, Vec<String>)>(
                        "SELECT current_data,score,matches FROM projects WHERE canonical=$1",
                    )
                    .bind(key)
                    .fetch_one(db)
                    .await?;
                card(&r, &score, &p)
            } else {
                store::watch(db, &key, cmd == "/watch").await?;
                format!(
                    "{} · {}",
                    arg,
                    if cmd == "/watch" {
                        "наблюдение включено"
                    } else {
                        "наблюдение снято"
                    }
                )
            }
        }
        "/stats" => {
            let (p, r, e, w): (i64, i64, i64, i64) = sqlx::query_as(
                "SELECT (SELECT count(*) FROM projects), (SELECT count(*) FROM scan_runs),
 (SELECT count(*) FROM source_errors), (SELECT count(*) FROM watchlist)",
            )
            .fetch_one(db)
            .await?;
            format!("Проектов {p} · запусков {r} · ошибок {e} · в наблюдении {w}")
        }
        "/clusters" => sqlx::query_scalar::<_, String>(
            "SELECT topic||' · '||cardinality(projects) FROM active_clusters
 ORDER BY first_seen DESC,cardinality(projects) DESC LIMIT 15",
        )
        .fetch_all(db)
        .await?
        .join("\n"),
        "/profile" | "/search" if arg.is_empty() => "Добавьте запрос после команды.".into(),
        "/profile" | "/search" | "/today" | "/week" | "/commercial" | "/security" => {
            list(db, cmd, arg, &[], 0).await?
        }
        _ => concat!(
            "/today /week /profile ai /search запрос /inspect owner/repo ",
            "/watch owner/repo /unwatch owner/repo /clusters /commercial /security /stats"
        )
        .into(),
    };
    Ok(if out.is_empty() {
        "Пока нет результатов.".into()
    } else {
        out
    })
}
async fn enqueue(db: &PgPool, key: &str, kind: &str, body: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO notifications(event_key,kind,body) VALUES($1,$2,$3) ON CONFLICT DO NOTHING",
    )
    .bind(key)
    .bind(kind)
    .bind(body.chars().take(3900).collect::<String>())
    .execute(db)
    .await?;
    Ok(())
}
pub async fn events(db: &PgPool, c: &Config, id: i64, r: &RawProject, s: &Value) -> Result<()> {
    let t = &c.telegram;
    if !t.enabled {
        return Ok(());
    }
    let (watched,matches):(bool,Vec<String>)=sqlx::query_as("SELECT EXISTS(SELECT 1 FROM watchlist w WHERE w.canonical=p.canonical),matches FROM projects p WHERE id=$1").bind(id).fetch_one(db).await?;
    if !watched && !t.profiles.is_empty() && !matches.iter().any(|m| t.profiles.contains(m)) {
        return Ok(());
    }
    let good = s["total"].as_i64().unwrap_or(0) >= c.scanner.min_score_for_notification
        && !matches!(
            s["category"].as_str(),
            Some(
                "дубликат"
                    | "заброшенный"
                    | "не подходит"
                    | "небезопасный"
                    | "хайп без подтверждённой ценности"
            )
        );
    let prev=sqlx::query_scalar::<_,Value>("SELECT raw_data->'data' FROM project_snapshots WHERE project_id=$1 AND fetched_at<$2 AND raw_data->>'source'=$3 AND ((raw_data->'data') ? 'release' OR raw_data->'data'->>'releases'='0') ORDER BY fetched_at DESC LIMIT 1").bind(id).bind(r.fetched_at).bind(&r.source).fetch_optional(db).await?;
    let day = r
        .fetched_at
        .with_timezone(&chrono_tz::Europe::Moscow)
        .date_naive();
    let d = &r.data;
    for kind in &t.notifications {
        let suffix = match kind.as_str() {
            "urgent" if good && s["category"] == "срочно проверить" => {
                day.to_string()
            }
            "growth"
                if (watched || good)
                    && s["metrics"]["growth_1d"].as_i64().unwrap_or_default() >= 50 =>
            {
                day.to_string()
            }
            "release"
                if (watched || good)
                    && d["release"].is_string()
                    && prev.as_ref().is_some_and(|p| p["release"] != d["release"]) =>
            {
                value(&d["release"])
            }
            "license" if (watched || good) && s["metrics"]["license_changed"] == true => {
                format!("{}-{day}", value(&d["license"]))
            }
            "security" if s["serious_findings"].as_u64().unwrap_or_default() > 0 => {
                use sha2::{Digest, Sha256};
                format!("{:x}", Sha256::digest(d["findings"].to_string()))
            }
            _ => continue,
        };
        enqueue(
            db,
            &format!("{id}:{kind}:{suffix}"),
            kind,
            &format!("{kind}\n{}", card(r, s, &matches)),
        )
        .await?;
    }
    Ok(())
}
async fn digest(db: &PgPool, c: &Config) -> Result<()> {
    let now = Utc::now().with_timezone(&chrono_tz::Europe::Moscow);
    let t = &c.telegram;
    for (kind, cmd, hour, title) in [
        ("daily", "/today", t.daily_hour, "Сегодня"),
        ("weekly", "/week", t.weekly_hour, "За неделю"),
    ] {
        if now.hour() < hour
            || kind == "weekly" && now.weekday() != chrono::Weekday::Mon
            || !t.notifications.iter().any(|k| k == kind)
        {
            continue;
        }
        let key = format!("{kind}:{}", now.date_naive());
        if sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM notifications WHERE event_key=$1)",
        )
        .bind(&key)
        .fetch_one(db)
        .await?
        {
            continue;
        }
        let out = list(
            db,
            cmd,
            "",
            &t.profiles,
            c.scanner.min_score_for_notification,
        )
        .await?;
        if !out.is_empty() {
            let intro = if kind == "daily" {
                match crate::llm::tasks::daily(db, &c.llm, &out).await {
                    Ok(Some(s)) => format!("Обзор ИИ · {s}\n\n"),
                    Ok(None) => String::new(),
                    Err(_) => {
                        tracing::warn!("daily AI summary unavailable; preserving source list");
                        String::new()
                    }
                }
            } else {
                String::new()
            };
            enqueue(db, &key, kind, &format!("{title}\n{intro}{out}")).await?
        }
    }
    Ok(())
}
async fn request(client: &reqwest::Client, c: &Config, method: &str, body: Value) -> Result<Value> {
    let res = client
        .post(format!(
            "https://api.telegram.org/bot{}/{method}",
            c.telegram.bot_token
        ))
        .json(&body)
        .send()
        .await
        .map_err(|e| e.without_url())?;
    let status = res.status();
    let data: Value = res.json().await.map_err(|e| e.without_url())?;
    ensure!(data["ok"] == true, "Telegram HTTP {status}");
    Ok(data["result"].clone())
}
fn authorized(m: &Value, id: &str) -> bool {
    m["chat"]["type"] == "private"
        && m["chat"]["id"]
            .as_i64()
            .is_some_and(|n| n.to_string() == id)
        && m["from"]["id"] == m["chat"]["id"]
}
async fn tick(client: &reqwest::Client, db: &PgPool, c: &Config) -> Result<()> {
    let off =
        sqlx::query_scalar::<_, Value>("SELECT value FROM settings WHERE key='telegram_offset'")
            .fetch_optional(db)
            .await?
            .unwrap_or(json!(0));
    let updates = request(
        client,
        c,
        "getUpdates",
        json!({"offset":off,"timeout":10,"allowed_updates":["message"]}),
    )
    .await?;
    for update in updates.as_array().context("updates")? {
        let id = update["update_id"].as_i64().context("update id")?;
        let m = &update["message"];
        if authorized(m, &c.telegram.chat_id)
            && let Some(text) = m["text"].as_str()
        {
            let response = match command(db, c, text).await {
                Ok(msg) => msg,
                Err(e) => {
                    tracing::warn!(error=%e,"command failed");
                    "Не удалось выполнить команду. Проверьте состояние источника или повторите позже.".into()
                }
            };
            enqueue(db, &format!("reply:{id}"), "reply", &response).await?;
        }
        sqlx::query("INSERT INTO settings VALUES('telegram_offset',$1) ON CONFLICT(key) DO UPDATE SET value=$1").bind(json!(id+1)).execute(db).await?;
    }
    digest(db, c).await?;
    for _ in 0..5 {
        let row=sqlx::query_as::<_,(i64,String)>("UPDATE notifications SET state='sending' WHERE id=(SELECT id FROM notifications WHERE state='pending' ORDER BY (kind='reply') DESC,id LIMIT 1 FOR UPDATE SKIP LOCKED) RETURNING id,body").fetch_optional(db).await?;
        let Some((id, msg)) = row else { break };
        let ok=request(client,c,"sendMessage",json!({"chat_id":c.telegram.chat_id,"text":msg,"link_preview_options":{"is_disabled":true}})).await;
        sqlx::query("UPDATE notifications SET state=$2,sent_at=CASE WHEN $2='sent' THEN now() END WHERE id=$1").bind(id).bind(if ok.is_ok(){"sent"}else{"uncertain"}).execute(db).await?;
        if ok.is_err() {
            bail!("Telegram delivery uncertain, review notification {id}")
        }
        tokio::time::sleep(Duration::from_millis(1100)).await;
    }
    Ok(())
}
pub async fn worker(db: PgPool, c: Config) -> Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    loop {
        let active = match c.effective(&db).await {
            Ok(s) if s.setup_complete && s.telegram.enabled => s,
            Ok(_) => {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
            Err(e) => {
                tracing::warn!(error=%e,"telegram settings unavailable");
                tokio::time::sleep(Duration::from_secs(20)).await;
                continue;
            }
        };
        if let Err(e) = tick(&client, &db, &active).await {
            tracing::warn!(error=%e,"telegram unavailable");
            tokio::time::sleep(Duration::from_secs(20)).await
        }
    }
}
#[test]
fn private_only() {
    let m = json!({"chat":{"id":1,"type":"private"},"from":{"id":1}});
    assert!(authorized(&m, "1"));
    assert!(!authorized(&m, "2"));
    assert!(!authorized(
        &json!({"chat":{"type":"group","id":1},"from":{"id":1}}),
        "1"
    ));
}
