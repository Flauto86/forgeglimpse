use super::*;

#[sqlx::test(migrations = "./migrations")]
async fn topic_feedback_is_reversible(db: sqlx::PgPool) -> Result<()> {
    let app = seed(&db).await?;
    sqlx::query("UPDATE projects SET matches=ARRAY[]::text[] WHERE id NOT IN(4,5,6)")
        .execute(&db)
        .await?;
    sqlx::query("UPDATE projects SET score=jsonb_build_object('total',80), first_seen='2025-01-01',
        current_data=jsonb_set(current_data,'{data,topics}',to_jsonb(ARRAY[CASE WHEN id=4 THEN 'cli' ELSE 'Sync' END]))
        WHERE id IN(4,5,6)").execute(&db).await?;
    let at = chrono::Utc::now();
    for (mark, expected) in [
        (Some("later"), vec![4, 5]),
        (Some("interesting"), vec![5, 4]),
        (Some("skip"), vec![4, 5]),
        (Some("using"), vec![5, 4]),
        (None, vec![4, 5, 6]),
    ] {
        sqlx::query("INSERT INTO recommendation_events(project_id,mark) VALUES(6,$1)")
            .bind(mark)
            .execute(&db)
            .await?;
        assert_eq!(
            selected(&app, Policy::QualityE03, false, at, None).await?,
            expected,
            "{mark:?}"
        );
    }
    Ok(())
}
