use super::*;

fn doc(id: i64, path: &str, body: &str) -> Document {
    Document {
        id,
        path: path.into(),
        kind: "source".into(),
        body: body.into(),
        partial: false,
        total: 1,
    }
}

fn signal<'a>(value: &'a Value, layer: &str, name: &str) -> Option<&'a Value> {
    value["signals"]
        .as_array()?
        .iter()
        .find(|s| s["layer"] == layer && s["name"] == name)
}

#[test]
fn traces_archived_imports_sql_and_line_numbers_without_returning_source() {
    let data = json!({"dependencies":[{"name":"tokio","locked":true}]});
    let tree =
        json!({"paths":["src/store.rs","src/api.rs","tests/service.rs","migrations/001.sql"]});
    let code = "use crate::{api, store};\nuse axum::Router;\nfn main() {\n let q=\"SELECT private_field FROM example\";\n}";
    let result = analyze(&data, &tree, vec![doc(4, "src/main.rs", code)]);
    let edges = result["edges"].as_array().unwrap();
    assert!(
        edges
            .iter()
            .any(|e| e[1] == "src/store.rs" && e[2] == "module" && e[3]["doc"] == 4)
    );
    assert!(
        edges
            .iter()
            .any(|e| e[1] == "src/api.rs" && e[3]["line"] == 1)
    );
    assert!(
        edges
            .iter()
            .any(|e| e[1] == "Axum" && e[2] == "import" && e[3]["line"] == 2)
    );
    assert!(edges.iter().any(|e| e[2] == "read" && e[3]["line"] == 4));
    assert!(signal(&result, "storage", "schema").is_some());
    assert!(signal(&result, "checks", "tests").is_some());
    assert_eq!(
        signal(&result, "stack", "Tokio").unwrap()["proof"][0]["source"],
        "lock"
    );
    assert!(!result.to_string().contains("private_field"));
}

#[test]
fn package_links_and_compose_only_reference_existing_services() {
    let result = analyze(
        &Value::Null,
        &Value::Null,
        vec![
            doc(
                1,
                "package.json",
                r#"{"main":"main.js","dependencies":{"react":"^18","express":"*","pg":"*"}}"#,
            ),
            doc(
                2,
                "compose.yml",
                "services:\n  web:\n    depends_on: [db, missing]\n  db:\n    image: postgres:16\n  worker:\n    depends_on:\n      - web\n",
            ),
            doc(3, "src/main.js", "import api from './app';"),
            doc(4, "src/app.ts", "import express from 'express';"),
        ],
    );
    let edges = result["edges"].as_array().unwrap();
    assert!(
        edges
            .iter()
            .any(|e| e[0] == "web" && e[1] == "db" && e[2] == "depends_on")
    );
    assert!(
        edges
            .iter()
            .any(|e| e[0] == "worker" && e[1] == "web" && e[3]["line"] == 8)
    );
    assert!(
        edges
            .iter()
            .any(|e| e[0] == "src/main.js" && e[1] == "src/app.ts")
    );
    assert!(!result.to_string().contains("missing"));
    assert_eq!(result["manifests"], 1);
    assert!(signal(&result, "ui", "React").is_some());
    assert!(signal(&result, "storage", "PostgreSQL").is_some());
    assert!(signal(&result, "entry", "declared").is_some());
}

#[test]
fn go_imports_and_docker_launch_are_separate_from_readme_claims() {
    let mut readme = doc(4, "README", "SQLAlchemy and SQLite are unsupported");
    readme.kind = "readme".into();
    let result = analyze(
        &Value::Null,
        &Value::Null,
        vec![
            doc(
                1,
                "main.go",
                "package main\nimport (\n\"net/http\"\n\"github.com/gin-gonic/gin\"\n)\nfunc main() {}",
            ),
            doc(2, "Dockerfile", "FROM local\nENTRYPOINT [\"/app\"]"),
            doc(3, "go.mod", "require github.com/jackc/pgx/v5 v5.0.0"),
            readme,
        ],
    );
    assert_eq!(result["code"], 1);
    assert_eq!(result["manifests"], 1);
    assert!(signal(&result, "api", "Gin").is_some());
    assert!(signal(&result, "integration", "HTTP").is_some());
    assert!(signal(&result, "storage", "PostgreSQL").is_some());
    assert!(signal(&result, "mentions", "SQLite").is_some());
    assert!(signal(&result, "storage", "SQLite").is_none());
    let launch = &signal(&result, "entry", "main").unwrap()["proof"];
    assert!(
        launch
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["path"] == "Dockerfile" && p["line"] == 2)
    );
}

#[test]
fn sparse_data_and_readme_never_fabricate_dependencies_or_edges() {
    let result = analyze(
        &json!({"language":"Python","readme":"Redis is unsupported. import fastapi"}),
        &Value::Null,
        vec![],
    );
    assert!(signal(&result, "stack", "Python").is_some());
    assert!(signal(&result, "mentions", "Redis").is_some());
    assert!(signal(&result, "storage", "Redis").is_none());
    assert!(signal(&result, "api", "FastAPI").is_none());
    assert_eq!(result["edges"], json!([]));
    assert_eq!(result["code"], 0);
    assert_eq!(result["tree_complete"], false);
}

#[test]
fn skips_sensitive_documents_and_limits_output() {
    let secret = doc(7, "secret.py", "import openai\npassword=xxxxxx000000000");
    let result = analyze(
        &Value::Null,
        &json!({"paths":["../main.py","vendor/app.py"]}),
        vec![secret],
    );
    assert_eq!(result["reviewed"], 0);
    assert!(signal(&result, "integration", "OpenAI").is_none());
    assert!(!result.to_string().contains("xxxxxx"));
    let code = (0..125)
        .map(|n| format!("import module{n}\n"))
        .collect::<String>();
    let tree = json!({"paths":(0..125).map(|n|format!("module{n}.py")).collect::<Vec<_>>()});
    let bounded = analyze(&Value::Null, &tree, vec![doc(1, "main.py", &code)]);
    assert_eq!(bounded["limited"], true);
    assert_eq!(bounded["edges"].as_array().unwrap().len(), 8);
}

#[test]
fn actual_paths_take_precedence_over_similarly_named_packages() {
    let result = analyze(
        &json!({"structure":["app/api.py","app/redis.py"]}),
        &Value::Null,
        vec![
            doc(
                1,
                "app/main.py",
                "from .api import app\nfrom .redis import cache\nfrom fastapi import FastAPI\n@app.get('/hello')\ndef hello(): pass",
            ),
            doc(
                2,
                "pyproject.toml",
                "[project]\ndependencies = [\"httpx>=1\", \"celery\"]",
            ),
        ],
    );
    assert!(signal(&result, "storage", "Redis").is_none());
    assert!(signal(&result, "api", "FastAPI").is_some());
    assert!(signal(&result, "jobs", "Celery").is_some());
    assert!(signal(&result, "integration", "HTTP").is_some());
    assert!(
        result["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e[1] == "app/api.py")
    );
}
