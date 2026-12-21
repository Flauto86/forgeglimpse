use chrono::Duration;
use forgeglimpse::{config::Config, model::RawProject, store};
use serde_json::json;
use sqlx::PgPool;

#[sqlx::test]
async fn readme_survives_light_and_partial_updates(db: PgPool) -> anyhow::Result<()> {
    let c = Config::load()?;
    let url = "https://github.com/org/tool";
    let mut project = RawProject::new("github", "org/tool", url, url);
    let first = project.fetched_at;
    let steps = [
        json!({"pushed_at":"v1","head_sha":"one","readme_sha":"a","readme":"first"}),
        json!({"pushed_at":"v1"}),
        json!({"pushed_at":"v2"}),
        json!({"pushed_at":"v2","head_sha":"two","readme_sha":"b","partial_errors":["blob"]}),
        json!({"description":"package metadata"}),
        json!({"pushed_at":"v3","head_sha":"three","readme_sha":"c","readme":"new"}),
        json!({"pushed_at":"v4","readme":""}),
        json!({"pushed_at":"v5"}),
    ];
    for (step, data) in steps.into_iter().enumerate() {
        project.data = data;
        project.source = if step == 4 { "npm" } else { "github" }.into();
        project.fetched_at = first + Duration::minutes(step as i64);
        let run = sqlx::query_scalar("INSERT INTO scan_runs(run_key) VALUES($1) RETURNING id")
            .bind(step.to_string())
            .fetch_one(&db)
            .await?;
        let (id, _, snapshot) = store::record(&db, &c, run, &[project.clone()], &[]).await?;
        let d: serde_json::Value =
            sqlx::query_scalar("SELECT current_data->'data' FROM projects WHERE id=$1")
                .bind(id)
                .fetch_one(&db)
                .await?;
        match step {
            0 | 1 => assert_eq!(d["readme"], "first"),
            2..=4 => {
                assert_eq!(d["readme"], "first");
                assert_eq!(d["readme_stale"], true);
                assert_eq!(d["readme_as_of"], json!(first));
                assert_eq!(d["readme_cached_sha"], "a");
                assert_eq!(d["head_sha"], project.data["head_sha"]);
                assert_eq!(d["readme_sha"], project.data["readme_sha"]);
                assert!(snapshot.data["readme"].is_null());
            }
            5 => {
                assert_eq!(d["readme"], "new");
                assert!(d["readme_stale"].is_null());
            }
            _ => assert_ne!(d["readme"], "new"),
        }
    }
    Ok(())
}
