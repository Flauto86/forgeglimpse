//! Deterministic scoring of an immutable snapshot. No network or wall clock.
use crate::model::RawProject;
use serde_json::{Value, json};

mod history;
mod novelty;
#[cfg(test)]
mod tests;

fn count(d: &Value, k: &str) -> Option<i64> {
    d[k].as_i64().filter(|n| *n >= 0)
}

fn text<'a>(d: &'a Value, k: &str) -> Option<&'a str> {
    d[k].as_str().map(str::trim).filter(|s| !s.is_empty())
}

#[derive(Default)]
struct Score {
    points: serde_json::Map<String, Value>,
    penalties: serde_json::Map<String, Value>,
    reasons: Vec<String>,
    risks: Vec<String>,
}

impl Score {
    fn award(&mut self, k: &str, title: &str, max: i32, items: &[(i32, &str)]) {
        let mut sum = 0;
        let mut parts = Vec::new();
        for (points, item) in items {
            if *points > 0 {
                sum += points;
                parts.push(format!("{item} +{points}"));
            }
        }
        debug_assert!(sum <= max);
        let explanation = if parts.is_empty() {
            "нет подтверждённых баллов".into()
        } else {
            parts.join(", ")
        };
        self.reasons
            .push(format!("{title} {sum}/{max} — {explanation}"));
        self.points.insert(k.into(), json!(sum));
    }

    fn deduct(&mut self, k: &str, n: i32, reason: &str) {
        self.penalties.insert(k.into(), json!(n));
        self.reasons.push(format!("{reason} −{n}"));
        self.risks.push(reason.into());
    }
}

fn growth(report: &mut Score, metrics: &Value) {
    let mut best = 0;
    let mut label = String::new();
    // Don't award overlapping windows twice. Downloads and pulls are useful
    // only for sources that publish cumulative counters.
    for (metric, title, scale) in [
        ("growth", "звёзд", 1.),
        ("forks", "форков", 0.3),
        ("pulls", "загрузок образа", 100.),
        ("downloads", "загрузок пакета", 100.),
    ] {
        for days in [1, 7, 30] {
            let key = format!("{metric}_{days}d");
            let Some(n) = count(metrics, &key).filter(|v| *v > 0) else {
                continue;
            };
            let span_key = if matches!(metric, "downloads" | "pulls") {
                format!("{metric}_span_{days}d_seconds")
            } else {
                format!("span_{days}d_seconds")
            };
            let Some(span) = count(metrics, &span_key).filter(|s| *s > 0) else {
                continue;
            };
            let hours = span as f64 / 3600.;
            let speed = n as f64 * 24. / hours / scale;
            let points = (((1. + speed).log2() * 2.5).ceil() as i32).clamp(1, 12);
            if points > best {
                best = points;
                label = format!("+{n} {title} за {hours:.1} ч");
            }
        }
    }
    let accelerated = metrics["acceleration"].as_f64().is_some_and(|v| v > 0.);
    let persistent = matches!(count(metrics, "growth_7d"), Some(1..))
        && matches!(count(metrics, "growth_1d"), Some(1..));
    report.award(
        "growth",
        "Динамика",
        15,
        &[
            (best, &label),
            (
                if accelerated && matches!(count(metrics, "growth_7d"), Some(1..)) {
                    2
                } else {
                    0
                },
                "ускорение недельного роста",
            ),
            (
                i32::from(persistent),
                "положительная динамика за день и неделю",
            ),
        ],
    );
}

struct UseCase {
    utility: String,
    commercial: String,
    checks: Vec<String>,
    market: bool,
}

fn assess_use(
    report: &mut Score,
    p: &RawProject,
    profiles: &[(String, i32)],
    body: &str,
    license_ok: bool,
) -> UseCase {
    let d = &p.data;
    let has = |terms: &[&str]| terms.iter().any(|s| body.contains(s));
    let description = text(d, "description").filter(|s| s.split_whitespace().count() >= 4);
    let runnable = d["quickstart"] == true || d["docker"] == true;
    let api = has(&[
        " api ",
        "sdk",
        "rest api",
        "library",
        "библиотек",
        "интеграц",
        "webhook",
        "plugin",
        "плагин",
        "cli ",
    ]);
    let cases = has(&[
        "use case",
        "how to",
        "example",
        "usage",
        "tutorial",
        "пример",
        "сценари",
        "задач",
    ]) || d["examples"] == true;
    let tested = d["sandbox_ok"] == true;
    let deployed = has(&[
        "self-host",
        "self host",
        "on-premise",
        "развертыван",
        "своём сервере",
    ]) || d["docker"] == true;
    let service = has(&[
        "saas",
        "hosted service",
        "cloud service",
        "multi-tenant",
        "облачный сервис",
    ]);
    let paid = has(&[
        "pricing",
        "paid plan",
        "enterprise edition",
        "commercial support",
        "тарифы",
        "платная версия",
    ]);
    let business = has(&[
        "enterprise",
        "business",
        "teams",
        "companies",
        "организаци",
        "компани",
        "команд",
        "b2b",
    ]);
    let ru = has(&[
        "russian language",
        "russian localization",
        "русский язык",
        "русская локализация",
        "российск",
        "русскоязыч",
    ]);
    let global = has(&[
        "internationalization",
        "i18n",
        "multilingual",
        "multi-language",
        "многоязыч",
    ]);
    let used = count(d, "downloads").is_some_and(|v| v >= 100)
        || count(d, "pulls").is_some_and(|v| v >= 100);
    report.award(
        "utility",
        "Польза",
        10,
        &[
            (
                2 * i32::from(description.is_some()),
                "содержательное описание",
            ),
            (2 * i32::from(runnable), "инструкция запуска или контейнер"),
            (2 * i32::from(cases), "примеры или сценарии"),
            (2 * i32::from(api), "указан способ интеграции"),
            (2 * i32::from(tested), "успешная проверка запуска"),
        ],
    );
    report.award(
        "commercial",
        "Коммерческие признаки",
        10,
        &[
            (2 * i32::from(paid), "упоминание платного предложения"),
            (2 * i32::from(business && cases), "корпоративные сценарии"),
            (i32::from(service), "облачная модель"),
            (
                i32::from(deployed && license_ok),
                "собственное развёртывание и определена лицензия",
            ),
            (
                i32::from(api && license_ok),
                "интеграция и определена лицензия",
            ),
            (
                i32::from(ru),
                "упоминание локализации на русский язык или российского рынка",
            ),
            (i32::from(global), "многоязычность"),
            (i32::from(used), "наблюдалось ≥100 загрузок"),
        ],
    );
    let linked = if profiles.is_empty() {
        "профили не совпали".into()
    } else {
        profiles
            .iter()
            .map(|(s, _)| s.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let target = if business {
        "возможны команды и компании"
    } else if api {
        "возможны разработчики интеграций"
    } else {
        "аудитория неизвестна"
    };
    let install = if tested {
        "есть успешная проверка запуска"
    } else if d["sandbox_ok"] == false {
        "проверка запуска не пройдена"
    } else if runnable {
        "есть ориентиры для запуска, трудоёмкость не проверена"
    } else {
        "условия установки неизвестны"
    };
    let integration = if api {
        "проверить совместимость API или интерфейса"
    } else {
        "способ интеграции не установлен"
    };
    let utility = format!(
        "По описанию источника — {}. Аудитория — {target}. Установка — {install}. Интеграция — {integration}. Связь с профилями — {linked}.",
        description.unwrap_or("назначение требует проверки")
    );
    let mut models = Vec::new();
    if service {
        models.push("SaaS")
    }
    if deployed {
        models.push("локальная поставка")
    }
    if deployed && business {
        models.push("услуги внедрения")
    }
    if api {
        models.push("компонент продукта")
    }
    let options = if models.is_empty() {
        "формат продукта неясен".into()
    } else {
        models.join(", ")
    };
    let payment = if paid {
        "есть упоминание платного предложения"
    } else {
        "платное предложение не выявлено"
    };
    let market_signal = |signal| {
        if signal {
            "есть языковой или региональный сигнал"
        } else {
            "данных недостаточно"
        }
    };
    let commercial = format!(
        "Гипотезы — {options}. Россия — {}. Международный рынок — {}. По материалам проекта {payment}. Размер рынка, платёжеспособность, стоимость копирования и конкурентное преимущество неизвестны.",
        market_signal(ru),
        market_signal(global)
    );
    let mut checks = vec![
        "Сверить заявленную задачу с реальным сценарием и альтернативами.".into(),
        "Проверить версионную совместимость, лицензию и условия зависимостей.".into(),
        "Проверить спрос у целевой аудитории, стоимость внедрения и воспроизводимость идеи.".into(),
    ];
    if !tested {
        checks.push("Проверить запуск только в изолированной среде.".into());
    }
    UseCase {
        utility,
        commercial,
        checks,
        market: paid || business && used,
    }
}

pub fn evaluate(
    current: &RawProject,
    history: &[RawProject],
    peers: &[RawProject],
    profiles: &[(String, i32)],
    denied: &[String],
) -> Value {
    let d = &current.data;
    let m = history::metrics(current, history);
    let mut score = Score::default();
    let yes = |k: &str| d[k] == true;
    let n = |k: &str| count(d, k).unwrap_or_default();
    let readme = text(d, "readme").unwrap_or_default();
    let chars = readme.chars().count();
    let body = format!(
        " {} {} ",
        text(d, "description").unwrap_or_default(),
        readme
    )
    .to_lowercase();
    let comparison = novelty::compare(current, peers, &body);
    score.award(
        "novelty",
        "Новизна",
        15,
        &[(comparison.points, "отличия от сопоставимых проектов")],
    );
    score.reasons.push(comparison.explanation.clone());
    growth(&mut score, &m);
    let license = text(d, "license");
    let known = license.is_some_and(|s| {
        !["NOASSERTION", "NONE", "UNKNOWN", "UNLICENSED"]
            .iter()
            .any(|x| s.eq_ignore_ascii_case(x))
    });
    let denied_license = |s: &str| denied.iter().any(|v| s.eq_ignore_ascii_case(v));
    let dependency_denied = d["dependencies"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|v| text(v, "license").is_some_and(denied_license));
    let incompatible = license.is_some_and(denied_license) || dependency_denied;
    let licensed = known && !incompatible;
    let ci_ok = matches!(text(d, "ci_state"), Some("success" | "passed"));
    let healthy_issues = count(d, "stale_issues") == Some(0) && n("issue_sample") > 0;
    let pr_fast = d["pr_close_hours"]
        .as_f64()
        .is_some_and(|h| (0.0..=168.).contains(&h));
    let release = text(d, "release").is_some() || n("releases") > 0;
    score.award(
        "health",
        "Качество",
        15,
        &[
            (3 * i32::from(licensed), "известная лицензия вне стоп-листа"),
            (3 * i32::from(yes("tests")), "тесты"),
            (2 * i32::from(yes("ci")), "CI"),
            (2 * i32::from(ci_ok), "успешный CI"),
            (
                i32::from(healthy_issues),
                "нет залежавшихся задач в выборке",
            ),
            (i32::from(pr_fast), "медиана закрытия PR ≤7 дней"),
            (2 * i32::from(release), "опубликован релиз"),
            (
                i32::from(text(d, "release_notes").is_some()),
                "примечания к релизу",
            ),
        ],
    );
    let recent = match count(&m, "inactive_days") {
        Some(0..=7) => 4,
        Some(8..=30) => 3,
        Some(31..=90) => 1,
        _ => 0,
    };
    let active = n("active_contributors");
    let steady = m["stability"].as_f64().is_some_and(|v| v >= 0.75);
    score.award(
        "activity",
        "Активность",
        10,
        &[
            (recent, "недавние изменения или релиз"),
            (active.min(3) as i32, "активные авторы в выборке"),
            (2 * i32::from(steady), "коммиты в ≥75% наблюдавшихся недель"),
            (i32::from(n("commits") >= 10), "минимум 10 коммитов"),
        ],
    );
    score.award(
        "docs",
        "Документация",
        10,
        &[
            (
                match chars {
                    0..=99 => 0,
                    100..=499 => 1,
                    500..=1199 => 2,
                    _ => 3,
                },
                "объём README",
            ),
            (3 * i32::from(yes("quickstart")), "быстрый старт"),
            (2 * i32::from(yes("examples")), "примеры"),
            (2 * i32::from(yes("docker")), "Docker"),
        ],
    );
    let use_case = assess_use(&mut score, current, profiles, &body, licensed);
    let priority = profiles
        .iter()
        .map(|(_, p)| *p)
        .max()
        .unwrap_or(0)
        .clamp(0, 10);
    score.award(
        "profile",
        "Профили",
        10,
        &[(priority, "максимальный приоритет совпадения")],
    );
    score.award(
        "community",
        "Сообщество",
        5,
        &[
            (2 * i32::from(n("contributors") >= 3), "минимум три автора"),
            (i32::from(n("forks") >= 2), "минимум два форка"),
            (i32::from(n("mentions") >= 2), "несколько источников"),
            (i32::from(n("mentions") >= 3), "три и более источников"),
        ],
    );

    let idle = count(&m, "inactive_days");
    let abandoned = yes("archived") || idle.is_some_and(|days| days > 365);
    let missing = d.get("license") == Some(&Value::Null)
        && current.source.eq_ignore_ascii_case("github")
        || matches!(license, Some("NONE" | "UNLICENSED"));
    let spike = count(&m, "growth_1d").is_some_and(|v| v >= 100);
    let hype = (spike || n("stars") >= 1000)
        && count(d, "forks").is_some_and(|forks| forks.saturating_mul(200) < n("stars"))
        && count(d, "contributors").is_some_and(|c| c <= 1)
        && n("mentions") < 2;
    let serious = d["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| {
            text(v, "severity")
                .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "high" | "critical"))
        })
        .count();
    let failed = d["sandbox_ok"] == false;
    if abandoned {
        score.deduct(
            "abandoned",
            20,
            "Архив или больше года без наблюдаемой активности",
        );
    }
    if missing {
        score.deduct("missing_license", 12, "Лицензия отсутствует");
    } else if !known {
        score.risks.push("Условия лицензии не установлены.".into());
    }
    if incompatible {
        score.deduct(
            "incompatible_license",
            20,
            if dependency_denied {
                "Лицензия зависимости в пользовательском стоп-листе"
            } else {
                "Лицензия в пользовательском стоп-листе"
            },
        );
    }
    if hype {
        score.deduct(
            "hype",
            12,
            "Аномалия звёзд при доле форков <0,5% и ≤1 авторе. Накрутка не доказана",
        );
    }
    if comparison.duplicate {
        score.deduct(
            "duplicate",
            20,
            "Вероятное дублирование README и других признаков",
        );
    }
    if serious > 0 {
        score.deduct(
            "security",
            30,
            "Обнаружены серьёзные сигналы безопасности, нужна проверка",
        );
    }
    if d["readme"].is_string() && chars < 100 && !yes("quickstart") {
        score.deduct("poor_docs", 5, "Очень короткий README без быстрого старта");
    }
    if failed {
        score.deduct(
            "launch_failed",
            10,
            "Проверка в изолированной среде завершилась ошибкой",
        );
    }
    if n("contributors") == 1 || active == 1 {
        score
            .risks
            .push("В выборке один автор. Возможна зависимость от одного разработчика.".into());
    }
    if m["license_changed"] == true {
        score
            .risks
            .push("Условия или файл лицензии изменились, нужно сверить версии.".into());
    }
    if n("stale_issues") > 0 {
        score
            .risks
            .push("В выборке есть задачи без обновлений более 90 дней.".into());
    }
    if matches!(text(d, "ci_state"), Some("failure" | "error" | "failed")) {
        score.risks.push("Сбой CI.".into());
    }
    if d["partial_errors"]
        .as_array()
        .is_some_and(|v| !v.is_empty())
    {
        score
            .risks
            .push("Часть данных источника недоступна.".into());
    }
    if !d["findings"].is_array() {
        score
            .risks
            .push("Нет результатов проверки безопасности.".into());
    } else if serious == 0
        && d["findings"]
            .as_array()
            .is_some_and(|a| a.iter().any(|f| f["severity"] == "medium"))
    {
        score
            .risks
            .push("Есть замечания безопасности средней серьёзности.".into());
    }
    let sum =
        |m: &serde_json::Map<String, Value>| m.values().filter_map(Value::as_i64).sum::<i64>();
    let total = (sum(&score.points) - sum(&score.penalties)).clamp(0, 100);
    let (category, category_reason) = if serious > 0 {
        ("небезопасный", "security")
    } else if incompatible {
        ("не подходит", "incompatible_license")
    } else if comparison.duplicate {
        ("дубликат", "duplicate")
    } else if abandoned {
        (
            "заброшенный",
            if yes("archived") {
                "archived"
            } else {
                "inactive_over_year"
            },
        )
    } else if hype {
        ("хайп без подтверждённой ценности", "hype")
    } else if missing || failed {
        (
            "интересный, но сырой",
            if missing {
                "missing_license"
            } else {
                "launch_failed"
            },
        )
    } else if total >= 80 && licensed && recent >= 3 && score.points["growth"].as_i64() >= Some(8) {
        ("срочно проверить", "review_now")
    } else if total >= 55
        && licensed
        && use_case.market
        && score.points["commercial"].as_i64() >= Some(6)
    {
        ("коммерчески интересный", "commercial")
    } else if total >= 65 && recent > 0 && licensed {
        ("перспективный", "promising")
    } else if total >= 40 && licensed && score.points["utility"].as_i64() >= Some(6) {
        ("полезный инструмент", "utility")
    } else if total >= 20 && score.points["health"].as_i64() < Some(5) {
        ("интересный, но сырой", "low_health")
    } else if total >= 10 || priority > 0 {
        ("наблюдать", "monitor")
    } else {
        ("не подходит", "below_threshold")
    };
    // Persist what the evaluator actually saw, rather than reconstructing
    // provenance later from a mutable card or newer source rows.
    let counter = |key: &str| {
        json!({
            "value": count(d, key), "source": d[format!("{key}_source")],
            "subject": d[format!("{key}_subject")], "evidence": d[format!("{key}_evidence")],
            "as_of": d[format!("{key}_as_of")],
            "window": if key == "downloads" { d["download_window"].clone() } else { Value::Null }
        })
    };
    let evidence_details = json!({
        "sources":d["sources"], "mentions":count(d,"mentions"),
        "batch_as_of":d["batch_as_of"], "detail_as_of":d["detail_as_of"],
        "readme_as_of":d["readme_as_of"], "readme_present":d["readme"].is_string(),
        "readme_stale":d["readme_stale"], "sandbox_as_of":d["sandbox_as_of"],
        "sandbox_ok":d["sandbox_ok"], "partial_errors":d["partial_errors"],
        "downloads":counter("downloads"), "pulls":counter("pulls")
    });
    json!({"version":"forgeglimpse/1","source":current.source,"url":current.url,"evidence":current.evidence,"fetched_at":current.fetched_at,
        "total":total,"category":category,"category_reason":category_reason,"evidence_details":evidence_details,
        "points":score.points,"penalties":score.penalties,
        "reasons":score.reasons,"metrics":m,"nearest":comparison.nearest,"kind":comparison.kind,"novelty":comparison.explanation,
        "utility":use_case.utility,"commercial":use_case.commercial,"risks":score.risks,"checks":use_case.checks,
        "serious_findings":serious,"profiles":profiles,
        "unknowns":"Пропуск показателя означает нехватку данных. Нулевой вклад не доказывает отсутствие свойства."})
}
