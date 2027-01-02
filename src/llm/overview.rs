//! Bounded, explicit cloud reviews. No daemon, automatic retries or fallback.
use super::{Llm, analysis_messages, tasks, vault};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sqlx::PgPool;

#[cfg(test)]
mod tests;

// Keep this expression compatible with external ru/1 importers. This is a
// change detector, not an authenticity check. Only interpolate this constant.
pub(crate) const SNAPSHOT: &str =
    "md5(jsonb_build_array(p.name,p.current_data->'source',d->'description',
    left(d->>'readme',3200),d->'readme_stale',d->'license',d->'language')::text)";
const SOURCE: &str = "projects p CROSS JOIN LATERAL (SELECT p.current_data->'data' d) metadata";
const README: &str = "CASE WHEN coalesce(d->>'readme_stale','false')='false'
    THEN left(d->>'readme',3200) END";
const ELIGIBLE: &str = "p.current_data->>'source' IN ('github','gitlab','codeberg','npm','pypi','crates','dockerhub','huggingface')
    AND coalesce(d->>'private','false')='false' AND coalesce(d->>'visibility','public')='public'";
const FIELDS: [&str; 9] = [
    "inference",
    "audience",
    "application",
    "integration",
    "alternatives",
    "risks",
    "hypothesis",
    "unknown",
    "checks",
];

fn schema() -> Value {
    let mut properties = json!({"quote":{"type":"string"}});
    for key in FIELDS {
        properties[key] = json!({"type":"string"});
    }
    json!({"type":"object","properties":properties,"required":([FIELDS.as_slice(), &["quote"]].concat()),"additionalProperties":false})
}

fn valid(v: &Value) -> bool {
    v.as_object().is_some_and(|obj| {
        obj.len() == FIELDS.len() + 1
            && v["quote"]
                .as_str()
                .is_some_and(|q| (12..=220).contains(&q.trim().chars().count()))
    }) && FIELDS.iter().all(|key| {
        v[key].as_str().is_some_and(|s| {
            let ru = s
                .chars()
                .filter(|c| matches!(c, 'А'..='я' | 'ё' | 'Ё'))
                .count();
            let letters = s.chars().filter(|c| c.is_alphabetic()).count();
            ru >= 6 && ru * 2 > letters && s.chars().count() <= 700 && !s.contains('\0')
        })
    })
}

fn options(args: &[String]) -> Result<(i64, i64)> {
    if args.is_empty() {
        return Ok((0, 0));
    }
    ensure!(
        matches!(args.len(), 2 | 3) && args[0] == "--send-public",
        "review-ru [--send-public COUNT [AFTER_ID]]"
    );
    let count = args[1].parse()?;
    let after = args.get(2).map(|s| s.parse()).transpose()?.unwrap_or(0);
    ensure!((1..=100).contains(&count) && after >= 0, "invalid range");
    Ok((count, after))
}

#[derive(sqlx::FromRow)]
struct Item {
    id: i64,
    fingerprint: String,
    facts: Value,
}

async fn pending(db: &PgPool, count: i64, after: i64) -> Result<Vec<Item>> {
    let sql = format!(
        "SELECT p.id,{SNAPSHOT} fingerprint,jsonb_strip_nulls(jsonb_build_object(
          'name',left(p.name,200),'source',p.current_data->>'source',
          'description',left(d->>'description',1200),'readme',{README},
          'license',left(d->>'license',120),'language',left(d->>'language',80))) facts
         FROM {SOURCE} WHERE p.id>$1 AND {ELIGIBLE}
          AND length(trim(concat_ws(' ',left(d->>'description',1200),{README})))>=30
          AND NOT EXISTS (SELECT FROM project_analyses a WHERE a.project_id=p.id
            AND task='overview_ru' AND version='ru/1' AND fingerprint={SNAPSHOT})
         ORDER BY p.id LIMIT $2"
    );
    Ok(sqlx::query_as(&sql)
        .bind(after)
        .bind(count)
        .fetch_all(db)
        .await?)
}

async fn save(db: &PgPool, item: &Item, route: &vault::Route, answer: &Value) -> Result<bool> {
    ensure!(valid(answer), "review failed structural or language checks");
    let sql = format!(
        "INSERT INTO project_analyses(project_id,task,provider,model,version,input,result,fingerprint)
         SELECT p.id,'overview_ru',$2,$3,'ru/1',$4,$5,$6 FROM {SOURCE}
         WHERE p.id=$1 AND {ELIGIBLE} AND {SNAPSHOT}=$6 ON CONFLICT DO NOTHING"
    );
    let quote = answer["quote"].as_str().context("missing quote")?.trim();
    let basis = ["description", "readme"]
        .into_iter()
        .find(|key| item.facts[key].as_str().is_some_and(|s| s.contains(quote)))
        .context("quote not found in source")?;
    let mut result_fields = answer.clone();
    result_fields.as_object_mut().unwrap().remove("quote");
    let result = sqlx::query(&sql)
        .bind(item.id)
        .bind(&route.provider)
        .bind(&route.model)
        .bind(json!({"basis":basis}))
        .bind(result_fields)
        .bind(&item.fingerprint)
        .execute(db)
        .await?;
    Ok(result.rows_affected() == 1)
}

async fn status(db: &PgPool) -> Result<()> {
    let sql = format!(
        "SELECT count(*),count(a.id),count(*) FILTER (WHERE a.id IS NULL AND {ELIGIBLE}
          AND length(trim(concat_ws(' ',left(d->>'description',1200),{README})))>=30),
          count(*) FILTER (WHERE a.input->>'basis'='metadata')
         FROM {SOURCE} LEFT JOIN project_analyses a ON a.project_id=p.id
          AND task='overview_ru' AND version='ru/1' AND fingerprint={SNAPSHOT}"
    );
    let (total, current, pending, metadata) = sqlx::query_as::<_, (i64, i64, i64, i64)>(&sql)
        .fetch_one(db)
        .await?;
    println!(
        "total={total} current={current} metadata_only={metadata} pending={pending} excluded_or_insufficient={}",
        total - current - pending
    );
    Ok(())
}

pub async fn run(db: &PgPool, cfg: &Llm, args: &[String]) -> Result<()> {
    let (count, after) = options(args)?;
    if count == 0 {
        return status(db).await;
    }
    // Session lock on a dedicated connection, never return it to the pool.
    let mut guard = db.acquire().await?;
    guard.close_on_drop();
    ensure!(
        sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_lock(723043,1)")
            .fetch_one(&mut *guard)
            .await?,
        "review already running"
    );
    let routes = vault::load(db).await?.routes;
    let route = routes
        .get("utility")
        .context("assign a cloud project analysis model first")?;
    ensure!(
        matches!(
            route.provider.as_str(),
            "openai" | "openrouter" | "anthropic" | "chatgpt"
        ),
        "a supported cloud route is required"
    );
    let items = pending(db, count, after).await?;
    println!("selected={} provider={}", items.len(), route.provider);
    for item in items {
        let messages = analysis_messages(&json!({
            "objective":"quote: приведи дословную непрерывную цитату из description или readme на языке источника (12–220 символов), подтверждающую назначение. В остальных полях кратко по-русски. inference: назначение по источнику; audience: для кого; application: пример применения; integration: трудоёмкость интеграции и зависимости без выдуманных сроков; alternatives: с чем и по какому признаку сравнить; risks: ограничения и лицензия; hypothesis: только гипотеза коммерческого спроса; unknown: пробелы; checks: как проверить. Если сведений нет, пиши «Недостаточно данных». Не утверждай, что запускал проект.",
            "observations":item.facts
        }));
        sqlx::query("SELECT 1").execute(&mut *guard).await?;
        println!("request id={}", item.id);
        let Ok(value) = tasks::execute(db, cfg, "utility", route, &messages, &schema()).await
        else {
            bail!("provider or connection unavailable; stopped without retry");
        };
        let saved = save(db, &item, route, &value).await?;
        println!("id={} saved={saved}", item.id);
    }
    Ok(())
}
