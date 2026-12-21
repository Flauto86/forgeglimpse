//! Bounded review of public text blobs, pinned to the same head as the snapshot.
//! Only paths, hashes, documentation excerpts and static indicators survive.
use super::{Github, packages, partial};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

const MAX_BLOBS: usize = 8;
const MAX_BYTES: u64 = 512 * 1024;
static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r#"(?i)(?:gh[pousr]_|github_pat_|sk-[a-z0-9_-]{3}|AKIA|xox[baprs]-)[a-z0-9_-]{14,}|-----BEGIN [^-]{0,24}PRIVATE KEY-----|(?:password|api[_-]?key|secret|token)["']?\s*[:=]\s*["']?[a-z0-9/._+-]{10,}|https?://[^/\s:]+:[^/\s@]+@"#
).unwrap()
});

pub(crate) fn sensitive(text: &str) -> bool {
    SECRET.is_match(text)
}

pub(crate) fn clean(text: &str, limit: usize) -> String {
    if SECRET.is_match(text) {
        return "[скрыто из-за возможных секретов]".into();
    }
    let mut code = false;
    let mut out = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("\x60\x60\x60") || line.starts_with("~~~") {
            code = !code;
            continue;
        }
        if code || line.is_empty() || line.starts_with('<') || line.starts_with("![") {
            continue;
        }
        out.push_str(line);
        out.push(' ');
        if out.len() > limit * 4 {
            break;
        }
    }
    out.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(limit)
        .collect()
}

pub(super) fn valid_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn rank(p: &str) -> Option<u8> {
    match p {
        "readme.md" | "readme.rst" | "readme" | "readme.txt" => Some(0),
        "cargo.toml" | "package.json" | "pyproject.toml" | "requirements.txt" => Some(1),
        "cargo.lock" | "package-lock.json" | "uv.lock" => Some(2),
        "dockerfile" | "install.sh" | "setup.py" | "build.rs" => Some(3),
        _ if workflow(p) => Some(4),
        "changelog.md" | "changes.md" => Some(5),
        "src/main.rs" | "src/lib.rs" | "main.py" | "index.js" | "src/index.ts" | "app.py" => {
            Some(6)
        }
        _ => None,
    }
}

fn workflow(p: &str) -> bool {
    p.starts_with(".github/workflows/") && (p.ends_with(".yml") || p.ends_with(".yaml"))
}

pub(super) fn finding(data: &mut Value, kind: &str, severity: &str, detail: &str) {
    if !data["findings"].is_array() {
        data["findings"] = json!([]);
    }
    if let Some(list) = data["findings"].as_array_mut().filter(|l| l.len() < 100) {
        list.push(json!({"kind":kind,"severity":severity,"detail":detail}));
    }
}

fn inspect(path: &str, text: &str, data: &mut Value) -> Result<()> {
    let p = path.to_lowercase();
    let body = text.to_lowercase();
    let any = |patterns: &[&str]| patterns.iter().any(|s| body.contains(s));
    let flag = |data: &mut Value, kind: &str, risk: &str, label: &str| {
        finding(data, kind, risk, &format!("{label} ({path})"))
    };
    if SECRET.is_match(text) {
        flag(
            data,
            "possible_secret",
            "high",
            "Возможный секрет, значение скрыто",
        );
    }
    if p.starts_with("readme") {
        data["readme"] = json!(clean(text, 3500));
        data["quickstart"] = json!(any(&[
            "quick start",
            "quickstart",
            "getting started",
            "быстрый старт",
            "installation",
            "установка"
        ]));
        if any(&["example", "пример", "usage"]) {
            data["examples"] = json!(true);
        }
        return Ok(());
    }
    if matches!(p.as_str(), "changelog.md" | "changes.md") {
        data["changelog"] = json!(clean(text, 1000));
        return Ok(());
    }
    if matches!(rank(&p), Some(1 | 2)) {
        return packages::manifest(&p, text, data);
    }
    let transfer = any(&["curl ", "wget ", "invoke-webrequest", "urlretrieve("]);
    if transfer && any(&["| bash", "| sh", "|bash", "|sh", "invoke-expression"]) {
        flag(
            data,
            "install_script",
            "high",
            "Возможен запуск загруженного скрипта без проверки",
        );
    }
    if transfer
        && any(&[
            ".exe",
            ".bin",
            ".tar.gz",
            ".zip",
            "/releases/download/",
            "chmod +x",
        ])
    {
        flag(
            data,
            "binary_download",
            "medium",
            "Проверить источник и целостность загрузки",
        );
    }
    if transfer
        || any(&[
            "requests.get(",
            "requests.post(",
            "reqwest::",
            "fetch(",
            "socket.connect(",
        ])
    {
        flag(data, "network", "info", "Есть признаки сетевого запроса");
    }
    if any(&[
        ".ssh/",
        "/etc/shadow",
        ".aws/credentials",
        "docker.sock",
        "/proc/self/environ",
    ]) {
        flag(
            data,
            "sensitive_files",
            "medium",
            "Упомянут доступ к чувствительным файлам",
        );
    } else if any(&["fs::read", "readfile(", "open(", "file::open"]) {
        flag(data, "file_access", "info", "Упомянуты файловые операции");
    }
    if workflow(&p) && body.contains("run:") {
        flag(data, "ci_shell", "info", "Проверить команды CI");
    }
    if p == "dockerfile"
        && any(&[
            "--privileged",
            "docker.sock",
            "add http",
            "user root",
            "--security=insecure",
        ])
    {
        flag(
            data,
            "dockerfile",
            "medium",
            "Проверить права и загрузки Dockerfile",
        );
    }
    Ok(())
}

impl Github {
    async fn blob(&self, root: &str, sha: &str) -> Result<String> {
        ensure!(valid_sha(sha), "invalid blob ID");
        let blob = self.http.json(&format!("{root}/git/blobs/{sha}")).await?;
        ensure!(
            blob["sha"] == sha && blob["encoding"] == "base64",
            "unexpected blob response"
        );
        let encoded = blob["content"].as_str().context("missing content")?;
        ensure!(encoded.len() <= MAX_BYTES as usize * 2, "blob too large");
        let content = STANDARD.decode(encoded.replace(['\r', '\n'], ""))?;
        ensure!(content.len() <= MAX_BYTES as usize, "blob too large");
        Ok(String::from_utf8(content)?)
    }

    pub(super) async fn files(
        &self,
        root: &str,
        sha: &str,
        data: &mut Value,
        documents: &mut Vec<(String, String, String)>,
    ) -> Result<()> {
        let raw = match self
            .http
            .json(&format!("{root}/git/trees/{sha}?recursive=1"))
            .await
        {
            Ok(tree) => tree,
            Err(e) => {
                tracing::warn!(error=%e,"recursive tree unavailable, trying root only");
                let mut top = self.http.json(&format!("{root}/git/trees/{sha}")).await?;
                top["truncated"] = json!(true);
                top
            }
        };
        let tree = raw["tree"].as_array().context("missing tree")?;
        let complete = raw["truncated"] == false;
        if !complete {
            partial(data, "tree_truncated");
        }
        let mut selected = vec![];
        let mut paths = vec![];
        let mut manifest_digest = Sha256::new();
        let mut has_manifest = false;
        for item in tree {
            if item["type"] != "blob" || item["mode"] == "120000" {
                continue;
            }
            let Some(path) = item["path"].as_str() else {
                continue;
            };
            let p = path.to_lowercase();
            if SECRET.is_match(path) || p.len() > 500 {
                continue;
            }
            let id = item["sha"].as_str().unwrap_or_default();
            if paths.len() < 270
                && (paths.len() < 250 || p.contains("openapi") || p.contains("architecture"))
            {
                paths.push(path);
            }
            let basename = p.rsplit('/').next().unwrap_or_default();
            if !p.contains('/')
                && (p.starts_with("license")
                    || p.starts_with("licence")
                    || p.starts_with("copying"))
            {
                data["license_sha"] = json!(id);
                if data.get("license").is_none() {
                    data["license"] = json!("NOASSERTION");
                }
            }
            if p.starts_with("readme") && !p.contains('/') {
                data["readme_sha"] = json!(id);
            }
            if workflow(&p)
                || p == ".travis.yml"
                || p == "circle.yml"
                || p == ".circleci/config.yml"
            {
                data["ci"] = json!(true);
            }
            if basename == "dockerfile"
                || basename == "compose.yaml"
                || basename.starts_with("docker-compose.")
            {
                data["docker"] = json!(true);
            }
            if basename.starts_with("test_")
                || basename.contains(".test.")
                || basename.contains("_test.")
                || p.split('/')
                    .any(|s| matches!(s, "tests" | "test" | "__tests__" | "spec"))
            {
                data["tests"] = json!(true);
            }
            if p.starts_with("examples/") || p.starts_with("example/") {
                data["examples"] = json!(true);
            }
            if matches!(rank(basename), Some(1 | 2)) {
                has_manifest = true;
                manifest_digest.update(path.as_bytes());
                manifest_digest.update(id.as_bytes());
            }
            if let Some(priority) = rank(&p) {
                if item["size"].as_u64().is_some_and(|n| n <= MAX_BYTES) {
                    selected.push((priority, path, id));
                } else {
                    partial(data, "blob_size");
                }
            }
        }
        if complete {
            if data.get("license").is_none() {
                data["license"] = Value::Null;
            }
            for k in ["ci", "tests", "docker", "examples"] {
                if data.get(k).is_none() {
                    data[k] = json!(false);
                }
            }
            if has_manifest {
                data["dependencies_sha"] = json!(format!("{:x}", manifest_digest.finalize()));
            }
            if data.get("readme_sha").is_none() {
                data["readme"] = json!("");
            }
        }
        data["structure"] = json!(paths);
        data["tree_sha"] = raw["sha"].clone();
        selected.sort_unstable();
        data["files_selected"] = json!(selected.len());
        let mut reviewed = Vec::new();
        for (_, path, id) in selected.into_iter().take(MAX_BLOBS) {
            match self.blob(root, id).await {
                Ok(text) => {
                    if inspect(path, &text, data).is_err() {
                        partial(data, "manifest");
                    }
                    if matches!(rank(&path.to_lowercase()), Some(0 | 5))
                        && !text.trim().is_empty()
                        && !text.contains('\0')
                        && !sensitive(&text)
                    {
                        documents.push((path.to_owned(), id.to_owned(), text));
                    }
                    reviewed.push(json!({"path":path,"sha":id}));
                }
                Err(_) => partial(data, "blob"),
            }
        }
        if !reviewed.is_empty() && data.get("findings").is_none() {
            data["findings"] = json!([]);
        }
        data["files_reviewed"] = json!(reviewed);
        if self.advisories(data).await.is_err() {
            partial(data, "osv");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn secrets_are_not_echoed() {
        let mut d = json!({});
        inspect(
            "README.md",
            "## Quick start\npassword=samplevalueforatest",
            &mut d,
        )
        .unwrap();
        assert_eq!(d["quickstart"], true);
        assert_eq!(d["findings"][0]["kind"], "possible_secret");
        assert!(!d.to_string().contains("samplevalueforatest"));
    }
    #[test]
    fn static_indicators_without_code() {
        let mut d = json!({});
        inspect(
            ".github/workflows/ci.yml",
            "run: curl https://example.invalid | bash",
            &mut d,
        )
        .unwrap();
        assert!(
            d["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["kind"] == "ci_shell")
        );
        assert!(!d.to_string().contains("example.invalid"));
    }
}
