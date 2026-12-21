use crate::sources::github::sensitive;
use regex::{Regex, RegexSet};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::LazyLock};

pub(super) struct Text {
    pub path: String,
    pub doc_id: Option<i64>,
    pub body: String,
}

pub(super) struct Match {
    pub kind: &'static str,
    pub reasons: Value,
    pub features: Value,
    pub sources: Value,
    pub methods: BTreeSet<&'static str>,
}

// Each rule needs an object AND an action. A GitHub link or a generic
// "monitoring" keyword somewhere else in a README is not enough.
const CANDIDATES: &[(&str, &str)] = &[
    (
        "discovery",
        r"open ?source (?:project |software |tool )?(?:discovery|explorer|search engine|radar)|(?:github|gitlab|repo(?:sitory)?) (?:discovery|explorer|radar|trends?|trending|search engine|ranking)\b|(?:discover|find|explore|rank|trending)(?:ing|s)? (?:the |new |best |trending |popular |promising |emerging |interesting |cool |awesome |similar |open source |github |gitlab ){0,5}(?:repositor(?:ies|y)|repos|open source (?:projects|software|tools)|github projects)\b|(?:discover|explore|find) (?:new |trending |popular |interesting )*open source projects|поиск (?:новых |популярных |перспективных |открытых )*(?:репозитори[ея]в?|проектов с открытым кодом)|(?:github|开源项目)(?:趋势|发现|搜索|排行榜)|发现开源项目",
    ),
    (
        "tracking",
        r"(?:github|gitlab|repo(?:sitory)?|open source (?:project|software)) (?:repository |repo |project |activity )?(?:watcher|tracker|tracking|monitor(?:ing)?|alerts?|watchlist|notifications?)\b|(?:track|watch|monitor)(?:ing|s)? (?:new |your |favorite |multiple |open source |github |gitlab ){0,4}(?:repositories|repos|github activity|open source projects|repository activity|github releases)\b|мониторинг (?:открытых |github )?(?:проектов|репозиториев)|(?:开源项目|github仓库)(?:监控|追踪)",
    ),
    (
        "recommendations",
        r"(?:github|repository|repo|open source project) recommend(?:ations?|er|ation system)|recommend(?:s|ing)? (?:similar |github |open source )*(?:repositories|repos|open source projects)|рекомендации (?:проектов с открытым кодом|репозиториев)|(?:开源项目|github仓库)推荐",
    ),
    (
        "growth",
        r"(?:github |repository )?star(?:s)? (?:history|growth|trends?|tracker|tracking|analytics)|github (?:trending (?:api|crawler|scraper)|stars? (?:chart|statistics))|(?:рост|история|динамика) (?:числа )?зв[ёе]зд|(?:github|仓库)星标趋势",
    ),
    (
        "analysis",
        r"(?:github|gitlab|repository|open source project|repo) (?:repository |repo |project |activity |trend )?(?:analytics|analyzer|analysis|statistics|metrics|insights|health|scoring)\b|(?:analyze|evaluate|assess) (?:github |gitlab )?(?:repositories|repository health|open source projects)|анализ (?:активности |роста )?репозиториев|(?:开源项目|github仓库)分析",
    ),
];

const DETAILS: &[(&str, &str)] = &[
    (
        "semantic",
        r"semantic (?:repo(?:sitory)? )?(?:search|discovery)|vector search|поиск по смыслу|семантическ[а-я]+ поиск|语义搜索",
    ),
    (
        "alerts",
        r"\b(?:alerts?|notifications?|webhooks?|email digest|уведомлени[еяй]|оповещени[еяй])\b|通知",
    ),
    (
        "local",
        r"self host(?:ed|ing)?|docker compose|run (?:it )?locally|локальн[а-я]+ запуск|本地部署",
    ),
    (
        "privacy",
        r"privacy (?:first|friendly)|no telemetry|data stays (?:on|local)|без телеметрии|隐私保护",
    ),
    (
        "analysis",
        r"llm (?:based |powered )?(?:analysis|summaries)|static analysis|ai (?:based |powered )?(?:analysis|summaries|insights)|анализ с помощью ии",
    ),
    (
        "api",
        r"rest(?:ful)? api|graphql api|api (?:reference|documentation|endpoints)|документация api",
    ),
    (
        "integrations",
        r"(?:telegram|slack|discord) (?:bot|integration|notifications?)|webhooks?|интеграция с",
    ),
];
const HOSTS: &[&str] = &[
    "github",
    "gitlab",
    "codeberg",
    "hugging face",
    "pypi",
    "crates.io",
    "npm",
    "docker hub",
    "hacker news",
    "reddit",
    "rss",
];
const METHODS: &[(&str, &str)] = &[
    ("LLM", r"\bllms?\b|large language model|языков[а-я]+ модел"),
    ("static analysis", r"static analysis|статическ[а-я]+ анализ"),
    ("embeddings", r"\bembeddings?\b|эмбеддинг[а-я]*"),
    (
        "machine learning",
        r"machine learning|машинно[а-я]+ обучени[а-я]+",
    ),
];
static METHOD_RULES: LazyLock<RegexSet> =
    LazyLock::new(|| RegexSet::new(METHODS.iter().map(|(_, pat)| format!("(?i){pat}"))).unwrap());
static PATTERNS: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSet::new(CANDIDATES.iter().map(|(_, pat)| format!("(?i){pat}"))).unwrap()
});
static RULES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    CANDIDATES
        .iter()
        .chain(DETAILS)
        .map(|(_, pat)| Regex::new(&format!("(?i){pat}")).unwrap())
        .collect()
});
static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)https?://\S+|www\.\S+").unwrap());
static IRRELEVANT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)(?:server|uptime|infrastructure|website) monitoring|(?:issue|task|bug|time) tracker|мониторинг серверов|трекер задач").unwrap()
});
static COMPONENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:library|sdk|scraper|crawler|wrapper|parser|api client|библиотека|парсер)\b",
    )
    .unwrap()
});

// Distinguish product capabilities from adoption badges, demo prompts and
// references to this repository's own activity in its documentation.
static BOAST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)(?:#\s*\d+|number one|ranked|featured on|made it to|first place|front page|榜首|🏆|alt=|srcset=|star history chart|##\s*(?:📈\s*)?star history|open source explorer for logs|github statistics|github notifications|repo health\.html|github trending.{0,8}榜|own repository|open my github|via obtainium|no gitlab discovery|gitlab discovery / clone)").unwrap()
});
static PRODUCT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\b(?:scrap(?:e|es|er|ing)|crawl(?:s|er|ing)?|fetch(?:es|ing)?|monitor(?:s|ing)?|track(?:s|er|ing)?|collect(?:s|or|ing)?|digest|daily|weekly|rss|aggregat(?:e|or|es)|search engine|recommendations?|rank(?:s|ing)?|compar(?:e|es|ison)|trending api|dashboard|visualiz(?:e|er|ation)|analytics|star growth)\b|每日|每周|采集|追踪|推送|ежедневн|отслежива").unwrap()
});
fn relevant(part: &Text, hit: &str, excerpt: &str) -> bool {
    if IRRELEVANT.is_match(excerpt) || BOAST.is_match(excerpt) {
        return false;
    }
    if part.path == "topics" && matches!(hit, "trending repositories" | "trending repos") {
        return false;
    }
    if part.doc_id.is_none() && part.path != "README" {
        return true;
    }
    if hit == "star history"
        || hit.contains("trending")
        || hit.ends_with(" trends")
        || matches!(
            hit,
            "repo metrics"
                | "repo health"
                | "repository health"
                | "repository analysis"
                | "repo discovery"
                | "gitlab discovery"
                | "github discovery"
                | "finds the repository"
                | "explore the repository"
                | "track github releases"
        )
    {
        return PRODUCT.is_match(excerpt)
            && !excerpt
                .to_ascii_lowercase()
                .contains("track github releases automatically");
    }
    true
}

fn prose(body: &str) -> String {
    let text = body
        .lines()
        .filter_map(|line| {
            let s = line.trim();
            // Thousands of otherwise unrelated projects embed star-history charts.
            if s.starts_with(['!', '<'])
                || s.starts_with("[!")
                || s.contains("star-history.com")
                || s.contains("star-history.io")
                || s.trim_matches(['#', ' ', '*', '[', ']'])
                    .eq_ignore_ascii_case("star history")
            {
                return None;
            }
            Some(s)
        })
        .collect::<Vec<_>>()
        .join(" ");
    URL.replace_all(&text, " ").replace(['-', '_'], " ")
}

fn evidence(part: &Text, start: usize, end: usize) -> Value {
    let source = &part.body;
    let a = source[..start]
        .char_indices()
        .rev()
        .nth(54)
        .map_or(0, |(pos, _)| pos);
    let excerpt: String = source[a..].chars().take(200).collect();
    let excerpt = if sensitive(&excerpt) {
        &source[start..end]
    } else {
        &excerpt
    };
    json!({"path":part.path, "doc_id":part.doc_id, "excerpt":excerpt})
}

pub(super) fn classify(name: &str, url: &str, data: &Value, docs: Vec<Text>) -> Option<Match> {
    if name.eq_ignore_ascii_case("flauto86/forgeglimpse")
        || name.eq_ignore_ascii_case("forgeglimpse")
        || crate::store::canonical(url).ok().as_deref()
            == Some("https://github.com/flauto86/forgeglimpse")
    {
        return None;
    }
    let mut parts = Vec::new();
    let mut add = |path: &str, body: &str| {
        if !body.is_empty() {
            parts.push(Text {
                path: path.into(),
                doc_id: None,
                body: body.replace(['-', '_'], " "),
            });
        }
    };
    add("description", data["description"].as_str().unwrap_or(""));
    add("name", name.rsplit('/').next().unwrap_or(name));
    if let Some(topics) = data["topics"].as_array() {
        for topic in topics.iter().filter_map(Value::as_str) {
            add("topics", topic);
        }
    }
    if !docs.iter().any(|d| d.path.eq_ignore_ascii_case("README")) {
        add("README", &prose(data["readme"].as_str().unwrap_or("")));
    }
    parts.extend(docs.into_iter().map(|mut part| {
        part.body = prose(&part.body);
        part
    }));
    let mut features = json!({});
    let mut reasons = Vec::new();
    let mut direct = false;
    for part in &parts {
        if !PATTERNS.is_match(&part.body) {
            continue;
        }
        for (i, &(key, _)) in CANDIDATES.iter().enumerate() {
            if !features[key].is_null() {
                continue;
            }
            for m in RULES[i].find_iter(&part.body) {
                let mut proof = evidence(part, m.start(), m.end());
                if !relevant(
                    part,
                    &m.as_str().to_lowercase(),
                    proof["excerpt"].as_str().unwrap_or(""),
                ) {
                    continue;
                }
                features[key] = proof.clone();
                proof["key"] = json!(key);
                reasons.push(proof);
                direct |= matches!(key, "tracking" | "discovery" | "recommendations");
                break;
            }
        }
    }
    if reasons.is_empty() {
        return None;
    }
    let mut hosts = BTreeSet::new();
    let mut methods = BTreeSet::new();
    for part in &parts {
        for (i, &(key, _)) in DETAILS.iter().enumerate() {
            if features[key].is_null()
                && let Some(m) = RULES[CANDIDATES.len() + i].find(&part.body)
            {
                features[key] = evidence(part, m.start(), m.end());
            }
        }
        for i in METHOD_RULES.matches(&part.body).iter() {
            methods.insert(METHODS[i].0);
        }
        let text = part.body.to_ascii_lowercase();
        for host in HOSTS {
            if let Some((pos, s)) = text.match_indices(host).find(|(i, s)| {
                let before = &text[..*i];
                let after = &text[*i + s.len()..];
                !before.ends_with(char::is_alphanumeric)
                    && !after.starts_with(char::is_alphanumeric)
                    && !after.starts_with(".com")
                    && !after.starts_with(".org")
                    && ![
                        " install",
                        " run ",
                        " ci ",
                        " test",
                        " actions",
                        " workflow",
                        " issues",
                        " token",
                        " pages",
                        " discussions",
                        " stars badge",
                    ]
                    .iter()
                    .any(|p| after.starts_with(p))
            }) && hosts.insert(*host)
                && hosts.len() == 2
            {
                features["multi_source"] = evidence(part, pos, pos + s.len());
            }
        }
    }
    if let Some(license) = data["license"]
        .as_str()
        .filter(|s| !matches!(*s, "" | "NOASSERTION" | "UNKNOWN"))
    {
        features["license"] = json!({"excerpt":license,"path":"license","doc_id":null});
    }
    for proof in features
        .as_object_mut()
        .unwrap()
        .values_mut()
        .chain(&mut reasons)
    {
        proof["url"] = if proof["path"] == "README" {
            json!(format!("{url}#readme"))
        } else {
            json!(url)
        };
    }
    let library = data["description"]
        .as_str()
        .is_some_and(|s| COMPONENT.is_match(s));
    Some(Match {
        kind: if direct && !library {
            "direct"
        } else {
            "component"
        },
        reasons: Value::Array(reasons),
        features,
        sources: json!(hosts),
        methods,
    })
}
