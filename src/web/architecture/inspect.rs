use super::{Document, Proof, Report};
use regex::Regex;
use std::{collections::BTreeSet, sync::LazyLock};

type Signal = (&'static str, &'static str);

// Match package identifiers, not arbitrary prose inside code or configuration.
fn package(name: &str) -> Option<Signal> {
    Some(match name.to_ascii_lowercase().replace('_', "-").as_str() {
        "django" => ("api", "Django"),
        "fastapi" => ("api", "FastAPI"),
        "flask" => ("api", "Flask"),
        "express" => ("api", "Express"),
        "axum" => ("api", "Axum"),
        "actix-web" => ("api", "Actix Web"),
        "gin" => ("api", "Gin"),
        "spring-boot" | "spring-boot-starter-web" => ("api", "Spring Boot"),
        "graphql" | "async-graphql" => ("api", "GraphQL"),
        "grpc" | "grpcio" | "tonic" => ("api", "gRPC"),
        "react" | "react-dom" => ("ui", "React"),
        "vue" => ("ui", "Vue"),
        "svelte" => ("ui", "Svelte"),
        "next" | "nextjs" => ("ui", "Next.js"),
        "electron" => ("ui", "Electron"),
        "streamlit" => ("ui", "Streamlit"),
        "tauri" => ("ui", "Tauri"),
        "click" | "clap" | "typer" | "argparse" => ("entry", "CLI"),
        "sqlx" => ("storage", "SQLx"),
        "sqlalchemy" => ("storage", "SQLAlchemy"),
        "prisma" | "@prisma/client" => ("storage", "Prisma"),
        "postgres" | "postgresql" | "pgx" | "pg" | "psycopg" | "psycopg2" | "asyncpg"
        | "tokio-postgres" => ("storage", "PostgreSQL"),
        "rusqlite" | "sqlite" | "sqlite3" | "better-sqlite3" => ("storage", "SQLite"),
        "mysql" | "mysql2" | "pymysql" => ("storage", "MySQL"),
        "mongodb" | "mongo-driver" | "mongoose" | "pymongo" => ("storage", "MongoDB"),
        "redis" | "go-redis" | "ioredis" => ("storage", "Redis"),
        "elasticsearch" | "opensearch" => ("storage", "search"),
        "kafka" | "kafka-go" | "kafkajs" | "rdkafka" => ("jobs", "Kafka"),
        "celery" => ("jobs", "Celery"),
        "bullmq" => ("jobs", "BullMQ"),
        "rabbitmq" | "amqplib" | "pika" => ("jobs", "RabbitMQ"),
        "apscheduler" | "cron" | "node-cron" => ("jobs", "cron"),
        "reqwest" | "net/http" | "httpx" | "requests" | "axios" | "aiohttp" => {
            ("integration", "HTTP")
        }
        "octokit" | "@octokit/rest" | "pygithub" | "go-github" | "octocrab" => {
            ("integration", "GitHub")
        }
        "boto3" | "aws-sdk" | "aws-sdk-s3" => ("integration", "AWS"),
        "openai" | "go-openai" | "async-openai" => ("integration", "OpenAI"),
        "anthropic" | "@anthropic-ai/sdk" => ("integration", "Anthropic"),
        "aiogram" | "python-telegram-bot" | "teloxide" | "telegram" => ("integration", "Telegram"),
        "ollama" | "ollama-rs" => ("integration", "Ollama"),
        "torch" | "pytorch" => ("stack", "PyTorch"),
        "tensorflow" => ("stack", "TensorFlow"),
        "transformers" => ("stack", "Transformers"),
        "tokio" => ("stack", "Tokio"),
        "pytest" | "jest" | "vitest" | "playwright" | "@playwright/test" => ("checks", "tests"),
        "docker" => ("deploy", "Docker"),
        "kubernetes" => ("deploy", "Kubernetes"),
        "nginx" | "traefik" | "caddy" => ("deploy", "proxy"),
        _ => return None,
    })
}

pub(super) fn technology(report: &mut Report, name: &str, proof: &Proof) {
    if let Some((layer, label)) = package(name) {
        report.add(layer, label, proof);
    }
}

static MENTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\b(?:django|fastapi|flask|axum|graphql|grpc|react|vue|svelte|streamlit|sqlx|sqlalchemy|postgres(?:ql)?|sqlite3?|mysql|mongodb|redis|elasticsearch|kafka|celery|rabbitmq|openai|anthropic|telegram|ollama|pytorch|tensorflow|docker|kubernetes)\b").unwrap()
});

pub(super) fn mentions(report: &mut Report, text: &str, proof: &Proof) {
    for item in MENTION.find_iter(text).take(25) {
        if let Some((_, name)) = package(item.as_str()) {
            report.add("mentions", name, proof);
        }
    }
}

fn is_manifest(name: &str) -> bool {
    matches!(
        name,
        "package.json"
            | "cargo.toml"
            | "requirements.txt"
            | "pyproject.toml"
            | "go.mod"
            | "gemfile"
            | "pom.xml"
            | "composer.json"
            | "pubspec.yaml"
            | "build.gradle"
            | "build.gradle.kts"
    )
}
fn compose(name: &str) -> bool {
    matches!(
        name,
        "docker-compose.yml" | "docker-compose.yaml" | "compose.yml" | "compose.yaml"
    )
}

pub(super) fn path(report: &mut Report, path: &str) {
    let proof = Proof::new("path", path);
    let p = path.to_ascii_lowercase();
    let name = p.rsplit('/').next().unwrap_or_default();
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    let language = match ext {
        "py" => "Python",
        "rs" => "Rust",
        "go" => "Go",
        "js" | "jsx" | "mjs" => "JavaScript",
        "ts" | "tsx" => "TypeScript",
        "kt" => "Kotlin",
        "java" => "Java",
        "cs" => "C#",
        "cpp" | "cc" => "C++",
        "dart" => "Dart",
        "swift" => "Swift",
        "rb" => "Ruby",
        "php" => "PHP",
        "c" => "C",
        "ex" => "Elixir",
        _ => "",
    };
    if !language.is_empty() {
        report.add("stack", language, &proof);
    }
    if is_manifest(name) {
        report.add("stack", "manifest", &proof);
    }
    if name.starts_with("dockerfile") || compose(name) {
        report.add("deploy", "Docker", &proof);
    }
    if p.starts_with(".github/workflows/") || matches!(name, ".gitlab-ci.yml" | ".travis.yml") {
        report.add("checks", "CI", &proof);
    }
    if p.split('/')
        .any(|s| matches!(s, "test" | "tests" | "__tests__" | "spec"))
        || name.starts_with("test_")
        || name.contains("_test.")
        || name.contains(".test.")
        || name.contains(".spec.")
    {
        report.add("checks", "tests", &proof);
        return;
    }
    if matches!(
        name,
        "main.rs"
            | "main.go"
            | "main.py"
            | "__main__.py"
            | "manage.py"
            | "app.py"
            | "server.js"
            | "server.ts"
            | "index.ts"
            | "index.js"
            | "main.ts"
            | "main.tsx"
            | "main.java"
            | "program.cs"
            | "main.cpp"
            | "main.c"
            | "main.kt"
            | "main.dart"
            | "index.php"
            | "main.js"
            | "wsgi.py"
            | "asgi.py"
    ) {
        report.add("entry", "main", &proof);
    }
    for part in p
        .split('/')
        .map(|segment| segment.split('.').next().unwrap_or_default())
    {
        if let Some((layer, label)) = match part {
            "api" | "controllers" | "handlers" | "routes" | "router" | "openapi" => {
                Some(("api", "routes"))
            }
            "migrations" | "schema" => Some(("storage", "schema")),
            "storage" | "db" | "repositories" | "models" => Some(("storage", "models")),
            "workers" | "jobs" | "tasks" | "scheduler" => Some(("jobs", "workers")),
            "frontend" | "ui" | "views" | "pages" | "components" | "templates" => {
                Some(("ui", "views"))
            }
            "cli" => Some(("entry", "CLI")),
            "integrations" | "clients" | "adapters" | "connectors" => {
                Some(("integration", "adapters"))
            }
            "k8s" | "helm" => Some(("deploy", "Kubernetes")),
            "services" | "core" | "domain" => Some(("domain", "services")),
            _ => None,
        } {
            report.add(layer, label, &proof);
        }
    }
}

// Only resolve imports against known paths. Unknown identifiers never leave
// this function, and the local filesystem is never consulted.
fn resolve<'a>(from: &str, module: &str, paths: &BTreeSet<&'a str>) -> Option<&'a str> {
    let parent = from.rsplit_once('/').map_or("", |(p, _)| p);
    let mut target = module.replace("::", "/");
    if from.ends_with(".java") || from.ends_with(".kt") {
        target = target.replace('.', "/");
    }
    if let Some(local) = target.strip_prefix("self/") {
        target = format!("./{local}");
    }
    if let Some(local) = target.strip_prefix("super/") {
        target = format!("../{local}");
    }
    if from.ends_with(".py") {
        let relative = module.len() - module.trim_start_matches('.').len();
        target = module[relative..].replace('.', "/");
        if relative > 0 {
            target = format!("./{}{target}", "../".repeat(relative - 1));
        }
    }
    if target.starts_with('.') {
        let mut parts: Vec<_> = parent.split('/').filter(|p| !p.is_empty()).collect();
        for segment in target.split('/') {
            match segment {
                "." | "" => {}
                ".." => {
                    parts.pop()?;
                }
                _ => parts.push(segment),
            }
        }
        target = parts.join("/");
    }
    if let Some(rest) = target.strip_prefix("crate/") {
        target = rest.into();
    }
    for _ in 0..3 {
        for prefix in ["", "src/", "src/main/java/", "src/main/kotlin/"] {
            for suffix in [
                "",
                ".rs",
                "/mod.rs",
                ".py",
                "/__init__.py",
                ".js",
                ".ts",
                ".java",
                ".kt",
                ".tsx",
                ".jsx",
                "/index.ts",
                "/index.js",
            ] {
                if let Some(path) = paths.get(format!("{prefix}{target}{suffix}").as_str()) {
                    return Some(*path);
                }
            }
        }
        if !from.ends_with(".rs") && !from.ends_with(".java") {
            break;
        }
        target = target.rsplit_once('/')?.0.into();
    }
    None
}

static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r#"^(?:(?:pub\s+)?(?:use|mod)\s+|from\s+|import\s+(?:[^;]*?\s+from\s+)?['"]?|(?:const|let|var)\s+[^=]+= *require\(['"])([a-zA-Z0-9_@./:-]{1,130})"#).unwrap()
});
static ENTRY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r#"^(?:((?:pub |async )*fn |func |(?:int |void )|public static void )main\s*\(|if __name__\s*==\s*['"]__main__['"]|(?:CMD|ENTRYPOINT)\s+)"#).unwrap()
});
static ROUTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"^(?:@(?:app|router)\.|(?:app|router)?\.)(?:get|post|put|delete|patch|route)\(\s*['"]/"#,
    )
    .unwrap()
});
static SQL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r#"(?i)\b(select [^;]{1,100} from |insert into |delete from |update \w+ set |create table )"#).unwrap()
});
static JSON_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""([a-zA-Z0-9@/_.-]{1,80})"\s*:"#).unwrap());
static PY_DEP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"["']([a-zA-Z0-9_.-]{1,80})(?:["'><=~!\[])"#).unwrap());
static DEP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^(?:["']?([a-zA-Z0-9@/_.-]{1,80})["']?\s*(?:[=:><~!\[]|$))"#).unwrap()
});

fn manifest(report: &mut Report, file: &str, line: &str, proof: &Proof) {
    match file {
        "package.json" | "composer.json" => {
            for key in JSON_NAME.captures_iter(line) {
                match &key[1] {
                    "main" | "bin" => report.add("entry", "declared", proof),
                    "test" => report.add("checks", "tests", proof),
                    name => technology(report, name, proof),
                }
            }
        }
        "go.mod" => {
            let name = line
                .trim_start_matches("require ")
                .split_whitespace()
                .next()
                .unwrap_or_default();
            if name.contains('/') {
                for part in name.split('/').skip(2) {
                    technology(report, part, proof);
                }
            }
        }
        "pom.xml" | "build.gradle" | "build.gradle.kts" | "gemfile" => {
            if let Some(name) = line
                .strip_prefix("<artifactId>")
                .and_then(|s| s.strip_suffix("</artifactId>"))
            {
                technology(report, name, proof);
            }
            if line.starts_with("implementation") || line.starts_with("gem ") {
                for part in line.split(['\'', '"', ':']) {
                    technology(report, part, proof);
                }
            }
        }
        _ => {
            if let Some(parts) = DEP.captures(line) {
                technology(report, &parts[1], proof);
            }
            if file == "pyproject.toml" {
                for item in PY_DEP.captures_iter(line) {
                    technology(report, &item[1], proof);
                }
            }
            if matches!(line, "[[bin]]" | "[project.scripts]") {
                report.add("entry", "declared", proof);
            }
        }
    }
}

fn modules_are_local(path: &str, module: &str) -> bool {
    if path.ends_with(".go") {
        return false;
    }
    if [".js", ".jsx", ".ts", ".tsx", ".mjs"]
        .iter()
        .any(|suffix| path.ends_with(suffix))
    {
        return module.starts_with('.');
    }
    true
}

fn scan_import(report: &mut Report, proof: &Proof, module: &str, paths: &BTreeSet<&str>) {
    if module.len() > 160 {
        report.limited = true;
        return;
    }
    if modules_are_local(&proof.path, module)
        && let Some(target) = resolve(&proof.path, module, paths)
    {
        report.edge(&proof.path, target, "module", proof);
        return;
    }
    let first = module.split([':', '.', '/']).next().unwrap_or_default();
    let go_package = if proof.path.ends_with(".go") {
        module.split('/').skip(2).find_map(package)
    } else {
        None
    };
    let recognized = package(module).or_else(|| package(first)).or(go_package);
    if let Some((layer, name)) = recognized {
        report.add(layer, name, proof);
        report.edge(&proof.path, name, "import", proof);
    }
}

// Parse only the small, unambiguous subset of Compose needed for service
// references. No YAML expansion, interpolation, or external file reads.
fn services(report: &mut Report, doc: &Document) {
    let mut active = false;
    let mut indent = None;
    let mut current = "";
    let mut depends = None;
    let mut names = BTreeSet::new();
    let mut refs = vec![];
    for (i, line) in doc.body.lines().enumerate() {
        let item = line.trim();
        if item.is_empty() || item.starts_with('#') {
            continue;
        }
        let spaces = line.len() - line.trim_start().len();
        if spaces == 0 {
            active = item == "services:";
            continue;
        }
        if !active {
            continue;
        }
        if spaces == *indent.get_or_insert(spaces) {
            depends = None;
            current = item
                .strip_suffix(':')
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 64
                        && s.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
                })
                .unwrap_or_default();
            if !current.is_empty() {
                names.insert(current);
            }
            continue;
        }
        if let Some(list) = item.strip_prefix("depends_on:") {
            depends = Some(spaces);
            if let Some(values) = list
                .trim()
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
            {
                for name in values.split(',') {
                    refs.push((current, name.trim(), i + 1));
                }
            }
        } else if depends.is_some_and(|n| spaces > n) {
            if let Some(name) = item.strip_prefix("- ").or_else(|| item.strip_suffix(':')) {
                refs.push((current, name.trim(), i + 1));
            }
        } else {
            depends = None;
        }
    }
    for (from, name, n) in refs {
        let to = name.trim_matches(['\'', '"']);
        if names.contains(from) && names.contains(to) {
            report.edge(from, to, "depends_on", &Proof::line("config", doc, n));
        }
    }
}

pub(super) fn document(
    report: &mut Report,
    doc: &Document,
    paths: &BTreeSet<&str>,
) -> &'static str {
    let file = doc
        .path
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let kind = if is_manifest(&file) {
        "manifest"
    } else if compose(&file) || file.starts_with("dockerfile") || doc.kind == "config" {
        "config"
    } else if doc.kind == "source" {
        "code"
    } else {
        "text"
    };
    if compose(&file) {
        services(report, doc);
    }
    let mut imports = 0;
    let mut go_block = false;
    for (i, line) in doc.body.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.len() > 4096 {
            report.limited = true;
            continue;
        }
        let proof = Proof::line(kind, doc, i + 1);
        if kind == "text" {
            if matches!(doc.kind.as_str(), "readme" | "guide") {
                mentions(report, line, &proof);
            }
            continue;
        }
        if line.starts_with("//")
            || line.starts_with("/*")
            || line.starts_with("# ")
            || line.starts_with("--")
        {
            continue;
        }
        if kind == "manifest" {
            manifest(report, &file, line, &proof);
            continue;
        }
        if kind == "config"
            && compose(&file)
            && let Some(image) = line.strip_prefix("image:")
        {
            technology(
                report,
                image
                    .trim()
                    .trim_matches(['\'', '"'])
                    .split(':')
                    .next()
                    .unwrap_or_default(),
                &proof,
            );
        }
        if ENTRY.is_match(line) {
            report.add("entry", "main", &proof);
        }
        if kind != "code" {
            continue;
        }
        if file.ends_with(".go") && line == "import (" {
            go_block = true;
            continue;
        }
        if go_block {
            if line == ")" {
                go_block = false;
                continue;
            }
            if let Some(module) = line.split('"').nth(1) {
                imports += 1;
                if imports <= 100 {
                    scan_import(report, &proof, module, paths);
                } else {
                    report.limited = true;
                }
            }
            continue;
        }
        if let Some(parts) = IMPORT.captures(line) {
            imports += 1;
            if imports <= 100 {
                if &parts[1] == "crate::"
                    && let Some((_, group)) = line.split_once('{')
                {
                    let list = group.trim_end_matches([';', '}']);
                    for item in list.split(',').take(8) {
                        scan_import(report, &proof, &format!("crate::{}", item.trim()), paths);
                    }
                } else {
                    scan_import(report, &proof, &parts[1], paths);
                }
            } else {
                report.limited = true;
            }
        }
        if ROUTE.is_match(line) {
            report.add("api", "routes", &proof);
        }
        if let Some(sql) = SQL.find(line) {
            let action = if sql.as_str().to_ascii_lowercase().starts_with("select") {
                "read"
            } else {
                "write"
            };
            report.add("storage", "SQL", &proof);
            report.edge(&doc.path, "SQL", action, &proof);
        }
        if line.starts_with("#[test]")
            || line.starts_with("#[tokio::test]")
            || line.starts_with("def test_")
        {
            report.add("checks", "tests", &proof);
        }
    }
    kind
}
