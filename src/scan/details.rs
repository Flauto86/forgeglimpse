use crate::store;
use anyhow::Result;
use sqlx::PgPool;

/// Alternate watched and ordinary repositories. Each group has its own FIFO:
/// a new arrival joins at first sight, a retry at its last actual attempt.
/// With a single slot, prefer the group least recently served.
pub(super) async fn plan(db: &PgPool, fresh: &[String], limit: usize) -> Result<Vec<String>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_scalar(
        "WITH candidates AS (
             SELECT canonical FROM projects WHERE canonical LIKE 'https://github.com/%'
             UNION SELECT canonical FROM watchlist WHERE canonical LIKE 'https://github.com/%'
             UNION SELECT unnest($1::text[])
         ), ranked AS (
             SELECT c.canonical, w.canonical IS NOT NULL AS watched,
                 row_number() OVER (
                     PARTITION BY (w.canonical IS NOT NULL)
                     ORDER BY coalesce(a.attempted_at, w.added_at, p.first_seen, now()), c.canonical
                 ) AS position,
                 max(a.attempted_at) OVER (PARTITION BY (w.canonical IS NOT NULL)) AS last_served
             FROM candidates c
             LEFT JOIN projects p USING (canonical)
             LEFT JOIN watchlist w USING (canonical)
             LEFT JOIN github_detail_attempts a USING (canonical)
         )
         SELECT substring(canonical FROM 20) FROM ranked
         ORDER BY position, last_served NULLS FIRST, watched DESC LIMIT $2",
    )
    .bind(fresh)
    .bind(limit as i64)
    .fetch_all(db)
    .await?)
}

pub(super) async fn attempted(db: &PgPool, name: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO github_detail_attempts VALUES ($1, clock_timestamp())
         ON CONFLICT (canonical) DO UPDATE SET attempted_at=excluded.attempted_at",
    )
    .bind(store::repo(name)?)
    .execute(db)
    .await?;
    Ok(())
}

#[sqlx::test]
async fn rotation_is_independent_of_sightings(db: PgPool) -> Result<()> {
    use std::collections::HashSet;

    let mut fresh = vec![];
    for i in 0..10 {
        let key = store::repo(&format!("org/watch{i}"))?;
        store::watch(&db, &key, true).await?;
        fresh.push(key);
        let key = store::repo(&format!("org/other{i}"))?;
        sqlx::query(
            "INSERT INTO projects(canonical,name,url,last_seen,current_data,score)
             VALUES ($1,'package',$1,now(),'{}','{}')",
        )
        .bind(key)
        .execute(&db)
        .await?;
    }
    assert!(plan(&db, &fresh, 0).await?.is_empty());
    let mut seen = HashSet::new();
    for _ in 0..10 {
        let next = plan(&db, &fresh, 2).await?;
        assert_eq!(next.len(), 2);
        assert!(next.iter().any(|n| n.starts_with("org/watch")));
        assert!(next.iter().any(|n| n.starts_with("org/other")));
        for name in next {
            // Simulate an HTTP failure: no project snapshot is written.
            attempted(&db, &name).await?;
            assert!(seen.insert(name));
        }
        sqlx::query("UPDATE projects SET last_seen=now()")
            .execute(&db)
            .await?;
    }
    let first = plan(&db, &[], 1).await?;
    attempted(&db, &first[0]).await?;
    let second = plan(&db, &[], 1).await?;
    assert_ne!(
        first[0].starts_with("org/watch"),
        second[0].starts_with("org/watch")
    );
    Ok(())
}
