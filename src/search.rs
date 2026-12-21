//! A match can span fields and different archived documents of one project.
use anyhow::Result;
use serde_json::{Value, json};
use sqlx::PgConnection;

pub(crate) async fn hits(db: &mut PgConnection, words: &[String]) -> Result<Value> {
    // Join titles live: renaming a profile never requires re-indexing documents.
    let rows = sqlx::query_as::<_, (i64, Vec<String>)>(
        "WITH fields AS (
          SELECT project_id,field,body FROM search_text
          UNION ALL
          SELECT p.id,'profile',search_fold(pr.settings->>'title')
          FROM profiles pr JOIN projects p ON p.matches @> ARRAY[pr.id] WHERE pr.active
        )
        SELECT project_id,array_agg(DISTINCT field ORDER BY field)
        FROM fields CROSS JOIN unnest($1::text[]) word
        WHERE strpos(body,word)>0
        GROUP BY project_id HAVING count(DISTINCT word)=cardinality($1)",
    )
    .bind(words)
    .fetch_all(db)
    .await?;
    Ok(Value::Array(
        rows.into_iter()
            .map(|(id, fields)| json!({"id":id,"fields":fields}))
            .collect(),
    ))
}
