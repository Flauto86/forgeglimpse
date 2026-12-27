use super::{RawProject, text};
use serde_json::{Value, json};
use std::collections::HashSet;
type Tokens = HashSet<String>;

fn words(s: &str) -> Tokens {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2)
        .take(1200)
        .map(str::to_lowercase)
        .collect()
}

fn strings<'a>(d: &'a Value, k: &str) -> impl Iterator<Item = String> + 'a {
    d[k].as_array()
        .into_iter()
        .flatten()
        .take(500)
        .filter_map(|v| {
            v.as_str()
                .or_else(|| v.get("name")?.as_str())
                .map(str::to_lowercase)
        })
}

fn cosine(a: &Value, b: &Value) -> Option<f64> {
    let a = a.as_array()?;
    let b = b.as_array()?;
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    let (mut ab, mut aa, mut bb) = (0., 0., 0.);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (x.as_f64()?, y.as_f64()?);
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    let score = ab / (aa * bb).sqrt();
    score.is_finite().then(|| score.clamp(0., 1.))
}

struct Features<'a> {
    project: &'a RawProject,
    dimensions: Vec<(&'static str, u32, usize, Tokens)>,
}
impl<'a> Features<'a> {
    fn new(p: &'a RawProject) -> Self {
        let d = &p.data;
        let paths: Tokens = strings(d, "structure").collect();
        let path_features = |needles: &[&str]| -> Tokens {
            paths
                .iter()
                .filter(|s| needles.iter().any(|needle| s.contains(needle)))
                .cloned()
                .collect()
        };
        let mut api = path_features(&["openapi", "swagger", "graphql", "routes", "/api/"]);
        api.extend(words(text(d, "api").unwrap_or_default()));
        let mut architecture = path_features(&[
            "architecture",
            "services/",
            "modules/",
            "crates/",
            "packages/",
            "plugins/",
        ]);
        architecture.extend(words(text(d, "architecture").unwrap_or_default()));
        Self {
            project: p,
            dimensions: vec![
                (
                    "readme",
                    32,
                    30,
                    words(text(d, "readme").unwrap_or_default()),
                ),
                (
                    "description",
                    14,
                    4,
                    words(text(d, "description").unwrap_or_default()),
                ),
                ("topics", 8, 1, strings(d, "topics").collect()),
                ("dependencies", 13, 2, strings(d, "dependencies").collect()),
                ("api", 6, 1, api),
                ("architecture", 6, 1, architecture),
                ("structure", 12, 4, paths),
                (
                    "name",
                    5,
                    1,
                    words(p.name.rsplit('/').next().unwrap_or_default()),
                ),
            ],
        }
    }
    fn compare(&self, other: &Self) -> Option<(f64, u32, Value)> {
        let mut signals = json!({});
        let mut weighted = 0.;
        let mut coverage = 0;
        for ((key, w, min, a), (_, _, _, b)) in self.dimensions.iter().zip(&other.dimensions) {
            if a.len().min(b.len()) < *min {
                continue;
            }
            let intersection = a.intersection(b).count();
            let j = intersection as f64 / (a.len() + b.len() - intersection) as f64;
            weighted += j * (*w as f64);
            coverage += w;
            signals[*key] = json!(j);
        }
        let (a, b) = (&self.project.data, &other.project.data);
        if a["embedding_model"] == b["embedding_model"]
            && let Some(c) = cosine(&a["embedding"], &b["embedding"])
        {
            signals["embedding"] = json!(c);
            weighted += c * 24.;
            coverage += 24;
        }
        if coverage > 0 {
            Some((weighted / (coverage as f64), coverage, signals))
        } else {
            None
        }
    }
}

pub(super) struct Comparison {
    pub nearest: Value,
    pub duplicate: bool,
    pub points: i32,
    pub explanation: String,
    pub kind: &'static str,
}

pub(super) fn compare(current: &RawProject, peers: &[RawProject], content: &str) -> Comparison {
    let target = Features::new(current);
    let mut nearest = Value::Null;
    let mut best = -1.;
    let mut duplicate = false;
    let mut compared = 0;
    let mut rich = 0;
    let mut strongest = 0f64;
    let canonical = crate::store::canonical(&current.url).ok();
    let cutoff = text(&current.data, "batch_as_of")
        .and_then(|s| s.parse::<chrono::DateTime<chrono::Utc>>().ok())
        .unwrap_or(current.fetched_at);
    for peer in peers.iter().filter(|p| {
        p.fetched_at <= cutoff
            && !p.url.eq_ignore_ascii_case(&current.url)
            && !canonical
                .as_ref()
                .is_some_and(|key| crate::store::canonical(&p.url).is_ok_and(|other| &other == key))
    }) {
        let Some((score, coverage, signals)) = target.compare(&Features::new(peer)) else {
            continue;
        };
        if coverage < 12 {
            continue;
        }
        compared += 1;
        let signal = |k: &str| signals[k].as_f64().unwrap_or(0.);
        let copy = signal("readme") >= 0.91
            && (signal("structure") >= 0.8
                || signal("dependencies") >= 0.9
                || (signal("description") >= 0.9 && signal("name") >= 0.8));
        if coverage >= 44 {
            rich += 1;
            strongest = strongest.max(score);
        }
        // A sparse description match is weaker than a multisignal match.
        let rank = if copy {
            2. + score
        } else {
            score * (coverage as f64 / 44.).min(1.)
        };
        if rank > best {
            best = rank;
            duplicate = copy;
            nearest = json!({"name":peer.name,"url":peer.url,"similarity":score,
                "signals":signals,"weight":coverage,"fetched_at":peer.fetched_at,"source":peer.source});
        }
    }
    let contains = |terms: &[&str]| terms.iter().any(|s| content.contains(s));
    let fork = current.data["fork"] == true;
    let wrapper = contains(&["wrapper", "обёртк", "обертк", "bindings for"]);
    let front = contains(&[
        "frontend for",
        "ui for",
        "interface for",
        "интерфейс для",
        "gui for",
    ]);
    let kind = if fork {
        "форк"
    } else if duplicate {
        "вероятная копия"
    } else if wrapper {
        "признаки обёртки"
    } else if front {
        "вероятно новый интерфейс"
    } else if contains(&[
        "prototype",
        "proof of concept",
        "research code",
        "прототип",
        "arxiv.org",
    ]) {
        "признаки исследовательского прототипа"
    } else if contains(&[
        "pricing",
        "enterprise edition",
        "paid plan",
        "тарифы",
        "платная версия",
    ]) {
        "признаки коммерческой ориентации"
    } else if current.data["quickstart"] == true && current.data["release"].is_string() {
        "признаки самостоятельного продукта"
    } else if rich >= 5 && strongest < 0.3 {
        "возможно самостоятельная разработка"
    } else {
        "тип разработки не установлен"
    };
    let cap = if duplicate {
        0
    } else if fork {
        2
    } else if wrapper {
        4
    } else if front {
        7
    } else {
        15
    };
    let points = if rich == 0 {
        0
    } else {
        let confidence = (4 + rich.min(11)) as f64;
        (confidence * (1. - strongest)).round() as i32
    }
    .min(cap);
    let explanation = if nearest.is_null() {
        format!("{kind}. Для сравнения недостаточно данных.")
    } else {
        format!(
            "{kind}. Похож на {} ({:.0}% по доступным признакам). Сравнений {compared}, из них с достаточным набором признаков {rich}. Уникальность не установлена.",
            nearest["name"].as_str().unwrap_or_default(),
            100. * nearest["similarity"].as_f64().unwrap_or(0.)
        )
    };
    Comparison {
        nearest,
        duplicate,
        points,
        kind,
        explanation,
    }
}
