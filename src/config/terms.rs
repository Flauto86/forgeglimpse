use super::{Profile, RawProject};
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

enum Platform {
    Avito,
    Vk,
    Messenger,
}

// Only expand known platform names. Keep specific phrases like "Claude Max" literal.
fn platform(word: &str) -> Option<Platform> {
    match word.strip_suffix(" open source").unwrap_or(word) {
        "avito" | "авито" | "avito marketplace" => Some(Platform::Avito),
        "vk" | "вк" | "вконтакте" | "vkontakte" | "vk social network" => {
            Some(Platform::Vk)
        }
        "max messenger" | "max-messenger" | "мессенджер макс" | "мессенджер max" => {
            Some(Platform::Messenger)
        }
        _ => None,
    }
}

impl Profile {
    fn platform_for(&self, word: &str) -> Option<Platform> {
        if matches!(word, "max" | "макс" | "мах")
            && self
                .keywords
                .iter()
                .chain(&self.synonyms)
                .chain(&self.topics)
                .any(|t| {
                    matches!(
                        platform(&t.trim().to_lowercase()),
                        Some(Platform::Messenger)
                    )
                })
        {
            return Some(Platform::Messenger);
        }
        platform(word)
    }

    /// Give each keyword one search slot before trying alternative spellings.
    pub fn search_terms(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut terms = Vec::new();
        for group in [&self.keywords, &self.synonyms] {
            let variants: Vec<_> = group
                .iter()
                .map(|term| {
                    let raw = term.trim();
                    match self.platform_for(&raw.to_lowercase()) {
                        Some(Platform::Avito) => vec!["avito", "avito-api", "авито"],
                        Some(Platform::Vk) => {
                            vec!["vk-api", "vk-bot", "vkontakte", "вконтакте", "vk"]
                        }
                        Some(Platform::Messenger) => vec!["max-bot", "max-messenger", "max.ru"],
                        None => vec![raw],
                    }
                })
                .collect();
            for i in 0..variants.iter().map(Vec::len).max().unwrap_or(0) {
                for &term in variants.iter().filter_map(|v| v.get(i)) {
                    if seen.insert(term.to_lowercase()) {
                        terms.push(term.to_owned());
                    }
                }
            }
        }
        terms
    }
}

fn contains(text: &str, word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    text.match_indices(word).any(|(i, _)| {
        !text[..i]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
            && !text[i + word.len()..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric)
    })
}

// Match phrases in repository slugs, tags and prose without losing C++, .NET, etc.
fn normalized(value: &str) -> String {
    value
        .to_lowercase()
        .replace(['-', '_', '‐', '‑', '–'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

static MESSENGER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?x)(?:^|[^\p{L}\p{N}])(?:",
        r"max\.ru|(?:max|макс|мах)[\x20_-]*(?:bots?|бот|messenger|мессенджер)",
        r"|(?:bots?|бот|messenger|мессенджер)[\x20_-]+(?:(?:for|для|в)[\x20_-]+)?(?:max|макс|мах)",
        r")(?:$|[^\p{L}\p{N}])"
    ))
    .expect("messenger terms")
});

pub(super) fn matches(p: &Profile, r: &RawProject) -> bool {
    p.matched_term(r).is_some()
}

impl Profile {
    pub(crate) fn matched_term(&self, r: &RawProject) -> Option<&str> {
        let p = self;
        // Neither the repository owner nor a phrase spanning two fields is evidence.
        let name = r.name.rsplit('/').next().unwrap_or_default();
        let description = r.data["description"].as_str().unwrap_or_default();
        let tags: Vec<_> = r.data["topics"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t.as_str())
            .map(normalized)
            .filter(|t| !t.is_empty())
            .collect();
        let content = format!(
            "{}\n{}\n{}",
            normalized(name),
            normalized(description),
            tags.join("\n")
        );
        if p.exclude
            .iter()
            .any(|term| contains(&content, &normalized(term)))
        {
            return None;
        }
        let content = content.as_str();
        p.keywords
            .iter()
            .chain(&p.synonyms)
            .find(|term| {
                let word = normalized(term);
                match p.platform_for(&word) {
                    Some(Platform::Avito) => {
                        contains(content, "avito") || contains(content, "авито")
                    }
                    Some(Platform::Vk) => [
                        "vk",
                        "вк",
                        "вконтакте",
                        "vkontakte",
                        "vkbot",
                        "vkapi",
                        "vkbottle",
                    ]
                    .iter()
                    .any(|t| contains(content, t)),
                    Some(Platform::Messenger) => MESSENGER.is_match(content),
                    None => contains(content, &word),
                }
            })
            .or_else(|| {
                p.topics
                    .iter()
                    .find(|term| tags.contains(&normalized(term)))
            })
            .or_else(|| {
                p.languages.iter().find(|l| {
                    l.trim()
                        .eq_ignore_ascii_case(r.data["language"].as_str().unwrap_or_default())
                })
            })
            .map(String::as_str)
    }
}

// Asian scripts often have no spaces between words. ASCII acronyms still
// need real boundaries (e.g. OMR must not match "tomorrow").
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(from = "String", into = "String")]
pub struct Phrase {
    pub raw: String,
    #[serde(skip)]
    needle: String,
    #[serde(skip)]
    unsegmented: bool,
}
impl From<Phrase> for String {
    fn from(t: Phrase) -> Self {
        t.raw
    }
}
impl From<String> for Phrase {
    fn from(raw: String) -> Self {
        let needle = normalized(&raw);
        let unsegmented = needle.chars().any(
            |c| matches!(c,'\u{3040}'..='\u{30ff}'|'\u{3400}'..='\u{9fff}'|'\u{ac00}'..='\u{d7af}'),
        );
        Self {
            raw,
            needle,
            unsegmented,
        }
    }
}
impl Phrase {
    fn found(&self, haystack: &str) -> bool {
        if self.unsegmented {
            haystack.contains(&self.needle)
        } else {
            contains(haystack, &self.needle)
        }
    }
}

pub(crate) struct Evidence {
    meta: String,
    doc: String,
}
impl Evidence {
    pub(crate) fn new(r: &RawProject) -> Self {
        let mut fields = vec![
            r.name.rsplit('/').next().unwrap_or_default(),
            r.data["description"].as_str().unwrap_or_default(),
        ];
        fields.extend(
            r.data["topics"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| t.as_str()),
        );
        let meta = fields
            .into_iter()
            .map(normalized)
            .collect::<Vec<_>>()
            .join("\n");
        let text = r.data["readme"].as_str().unwrap_or_default();
        let doc = if r.data["readme_stale"] == true || text == "[скрыто из-за возможных секретов]"
        {
            String::new()
        } else {
            normalized(text)
        };
        Self { meta, doc }
    }

    pub(crate) fn find(&self, p: &Profile) -> Option<serde_json::Value> {
        if p.exclude
            .iter()
            .any(|t| contains(&self.meta, &normalized(t)))
        {
            return None;
        }
        for rule in &p.rules {
            if rule.none.iter().any(|t| t.found(&self.meta)) {
                continue;
            }
            for (source, text) in [("metadata", &self.meta), ("readme", &self.doc)] {
                if text.is_empty() {
                    continue;
                }
                let terms: Option<Vec<_>> = rule
                    .all
                    .iter()
                    .map(|g| g.iter().find(|term| term.found(text)))
                    .collect();
                if let Some(terms) = terms {
                    if source == "readme"
                        && (rule.none.iter().any(|t| t.found(text))
                            || p.exclude.iter().any(|t| contains(text, &normalized(t))))
                    {
                        continue;
                    }
                    return Some(
                        serde_json::json!({"label":rule.label,"adapt":rule.adapt,"source":source,"terms":terms}),
                    );
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(keywords: &[&str]) -> Profile {
        let mut p = super::super::Config::load().unwrap().profiles.remove(0);
        p.keywords = keywords.iter().map(|&s| s.to_owned()).collect();
        p.synonyms.clear();
        p.languages.clear();
        p.topics.clear();
        p.exclude.clear();
        p
    }

    fn project(name: &str, description: &str) -> RawProject {
        let mut r = RawProject::new("github", name, "https://example.org/project", "test");
        r.data["description"] = description.into();
        r
    }

    #[test]
    fn grouped_evidence_requires_context_and_respects_exclusions() {
        let mut p = profile(&["attention"]);
        let rules = serde_json::json!([
            {"label":"Direct","all":[["gaze tracking","視線追跡"],["webcam","camera","カメラ"]],"none":["mock"],"adapt":false},
            {"label":"Component","all":[["pupil detection"]],"adapt":true,"none":[]}
        ]);
        p.rules = serde_json::from_value(rules.clone()).unwrap();
        assert_eq!(serde_json::to_value(&p.rules).unwrap(), rules);
        assert!(p.validate().is_ok());
        assert!(!p.matches(&project("eye/gaze-tracking", "attention transformer")));
        assert!(!p.matches(&project("gaze-tracking/webcam", "camera")));
        assert!(!p.matches(&project("a/mock", "Gaze tracking webcam")));
        assert!(p.matches(&project("a/test", "カメラによる視線追跡")));
        let mut r = project("a/test", "camera");
        r.data["readme"] = "Pupil detection".into();
        let (_, why) = Profile::classify(std::slice::from_ref(&p), &r);
        assert_eq!(why[&p.id]["adapt"], true);
        r.data["readme"] = "Webcam gaze-tracking".into();
        assert!(p.matches(&r));
        r.data["readme_stale"] = true.into();
        assert!(!p.matches(&r));
        p.rules[0].all.clear();
        assert!(p.validate().is_err());
    }

    #[test]
    fn phrases_stay_inside_one_field_and_exclusions_use_the_same_rules() {
        let mut p = profile(&["music teacher"]);
        p.synonyms.push("ear training".into());
        p.exclude.push("course homework".into());
        for name in [
            "org/music_teacher",
            "org/music-teacher",
            "org/Ear-Training-Companion",
        ] {
            assert!(p.matches(&project(name, "")));
        }
        assert!(p.matches(&project(
            "org/Ohrin",
            "Local Python/ML ear-training workbench"
        )));
        assert!(p.matches(&project("org/course", "Ear‑training")));
        assert!(!p.matches(&project("org/music", "teacher assistant")));
        assert!(!p.matches(&project("music-teacher/unrelated", "")));
        assert!(!p.matches(&project("org/music-teacher", "Course_Homework")));
        assert!(!p.matches(&project("org/gear-training", "")));
        let mut r = project("org/example", "");
        r.data["topics"] = serde_json::json!(["ear", "training"]);
        assert!(!p.matches(&r));
        r.data["topics"] = serde_json::json!(["ear-training"]);
        assert!(p.matches(&r));
    }

    #[test]
    fn image_classification_is_not_mineralogy() {
        let cfg = super::super::Config::load().unwrap();
        let mut vision = profile(&["computer vision"]);
        vision.topics.push("image-classification".to_owned());
        let minerals = profile(&["mineralogy", "gemstone classifier"]);
        // Exercise the actual installed profiles when present and the same rule
        // with a minimal pair in the smaller public starter configuration.
        let minerals = cfg
            .profiles
            .iter()
            .find(|p| p.id == "minerals")
            .unwrap_or(&minerals);
        let vision = cfg
            .profiles
            .iter()
            .find(|p| p.id == "vision")
            .unwrap_or(&vision);
        let mut mri = project("GlobaMove/brain-mri-tumor-softmax", "");
        mri.source = "huggingface".into();
        mri.data["topics"] = serde_json::json!([
            "keras",
            "medical-imaging",
            "brain-mri",
            "cnn",
            "research",
            "image-classification",
            "license:gpl-3.0",
            "region:us"
        ]);
        assert!(!minerals.matches(&mri));
        assert!(vision.matches(&mri));
        let stones = project(
            "rieseflo/gemstone-classifier",
            "Identify gemstones from photos",
        );
        assert!(minerals.matches(&stones));
    }

    #[test]
    fn topic_rules_require_a_whole_tag() {
        let mut p = profile(&["edtech"]);
        p.topics = vec!["education".into(), "music theory".into()];
        let mut r = project("org/education", "A demo for research and education");
        r.data["topics"] = serde_json::json!(["education-policy"]);
        assert!(!p.matches(&r));
        r.data["topics"] = serde_json::json!(["Music-Theory"]);
        assert!(p.matches(&r));
        p.exclude.push("music-theory".into());
        assert!(!p.matches(&r));
    }

    #[test]
    fn short_queries_cover_each_keyword_first() {
        let mut p = profile(&["VK social network open source", "MusicXML"]);
        p.synonyms = vec!["ВКонтакте".into(), "musicxml".into()];
        let terms = p.search_terms();
        assert_eq!(&terms[..3], ["vk-api", "MusicXML", "vk-bot"]);
        assert_eq!(terms.iter().filter(|s| *s == "vk-api").count(), 1);
        assert_eq!(
            terms
                .iter()
                .filter(|s| s.eq_ignore_ascii_case("musicxml"))
                .count(),
            1
        );
        for name in ["org/vkontakte", "org/vk_api", "org/vk-bot", "org/vkbot"] {
            assert!(p.matches(&project(name, "")));
        }
        assert!(!p.matches(&project("vk/example", "svk")));
    }

    #[test]
    fn marketplace_aliases_respect_exclusions() {
        let mut p = profile(&["Авито"]);
        assert_eq!(&p.search_terms()[..2], ["avito", "avito-api"]);
        let r = project("org/avito-api", "sample");
        assert!(p.matches(&r));
        p.exclude.push("sample".into());
        assert!(!p.matches(&r));
    }

    #[test]
    fn messenger_alias_requires_context() {
        let mut p = profile(&["max messenger"]);
        p.synonyms.push("MAX".into());
        assert_eq!(&p.search_terms()[..2], ["max-bot", "max-messenger"]);
        assert!(
            !p.search_terms()
                .iter()
                .any(|s| s.eq_ignore_ascii_case("max"))
        );
        for name in ["org/max-bot-api", "org/max_messenger", "org/maxbot"] {
            assert!(p.matches(&project(name, "")));
        }
        for description in ["Бот для MAX", "мессенджер МАКС", "API at dev.max.ru"]
        {
            assert!(p.matches(&project("org/sdk", description)));
        }
        for description in ["Claude Max", "max length", "3ds Max", "minimax-bot"] {
            assert!(!p.matches(&project("max-bot/example", description)));
        }
        assert!(profile(&["Claude Max"]).matches(&project("org/tool", "Claude MAX")));
    }
}
