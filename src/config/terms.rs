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
    let name = r.name.to_lowercase();
    let text = format!(
        "{name} {} {}",
        r.data["description"].as_str().unwrap_or_default(),
        r.data["topics"]
    )
    .to_lowercase();
    if p.exclude
        .iter()
        .any(|term| contains(&text, &term.to_lowercase()))
    {
        return false;
    }
    // A repository owner is not evidence of a platform integration.
    let content = &text[name.rfind('/').map_or(0, |i| i + 1)..];
    p.keywords
        .iter()
        .chain(&p.synonyms)
        .chain(&p.topics)
        .any(|term| {
            let word = term.trim().to_lowercase();
            match p.platform_for(&word) {
                Some(Platform::Avito) => contains(content, "avito") || contains(content, "авито"),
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
                None => contains(&text, &word),
            }
        })
        || p.languages
            .iter()
            .any(|l| l.eq_ignore_ascii_case(r.data["language"].as_str().unwrap_or_default()))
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
