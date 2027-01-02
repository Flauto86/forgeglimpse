use super::*;

#[test]
fn requires_explicit_limit_and_valid_russian() {
    assert_eq!(options(&[]).unwrap(), (0, 0));
    for invalid in ["0", "101", "-2", "all"] {
        assert!(options(&["--send-public".into(), invalid.into()]).is_err());
    }
    assert!(options(&["--send-public".into()]).is_err());
    assert!(options(&["--force".into(), "1".into()]).is_err());
    assert_eq!(
        options(&["--send-public".into(), "3".into(), "12".into()]).unwrap(),
        (3, 12)
    );
    let mut v = answer();
    assert!(valid(&v));
    v["inference"] = json!("Not a Russian review");
    assert!(!valid(&v));
    v = answer();
    v["extra"] = json!(true);
    assert!(!valid(&v));
}

fn answer() -> Value {
    json!({"quote":"Validates backup archives","inference":"Проверяет архивы резервных копий.","audience":"Администраторы серверов.",
        "application":"Сверка архива перед восстановлением.","integration":"Трудоёмкость неизвестна.",
        "alternatives":"Сравнить со штатной проверкой архиватора.","risks":"Проверить условия лицензии.",
        "hypothesis":"Возможна платная настройка.","unknown":"Спрос не подтверждён.",
        "checks":"Восстановить тестовые данные."})
}

#[sqlx::test(migrations = "./migrations")]
async fn resumes_without_duplicate_and_rechecks_source(db: PgPool) -> Result<()> {
    sqlx::query("INSERT INTO projects(canonical,name,url,last_seen,current_data,score)
         VALUES ('demo','demo','https://example.org',now(),$1,'{}'),
                ('empty','empty','https://example.net',now(),'{}','{}')")
        .bind(json!({"source":"github","data":{"description":"Validates backup archives before restoration.",
            "embedding":[42],"readme":"private-marker","readme_stale":true}}))
        .execute(&db).await?;
    let items = pending(&db, 10, 0).await?;
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert!(!item.facts.to_string().contains("private-marker"));
    assert!(!item.facts.to_string().contains("embedding"));
    let route = vault::Route {
        provider: "openai".into(),
        model: "fixture".into(),
    };
    let mut fabricated = answer();
    fabricated["quote"] = json!("not present in this source");
    assert!(save(&db, item, &route, &fabricated).await.is_err());
    assert!(save(&db, item, &route, &answer()).await?);
    assert!(!save(&db, item, &route, &answer()).await?);
    assert!(pending(&db, 10, 0).await?.is_empty());
    sqlx::query("UPDATE projects SET name='changed' WHERE id=$1")
        .bind(item.id)
        .execute(&db)
        .await?;
    let changed = pending(&db, 10, 0).await?;
    assert_eq!(changed.len(), 1);
    sqlx::query("UPDATE projects SET name='newer' WHERE id=$1")
        .bind(item.id)
        .execute(&db)
        .await?;
    assert!(!save(&db, &changed[0], &route, &answer()).await?);
    assert!(pending(&db, 10, item.id).await?.is_empty());
    Ok(())
}
