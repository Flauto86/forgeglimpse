//! E03 evidence-aware daily ranking. Labels from evaluation fixtures are not
//! inputs. Keep the legacy policy as a frozen control, not as the public route.
use super::*;
use chrono::{DateTime, Utc};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

#[derive(sqlx::FromRow)]
struct Candidate {
    id: i64,
    profile: String,
    priority: i32,
    first_seen: DateTime<Utc>,
    last_seen: DateTime<Utc>,
    last_day: Option<NaiveDate>,
    position: Option<i16>,
    total: i64,
    growth: Option<i64>,
    name: String,
    source: Option<String>,
    data: Value,
    score: Value,
}

fn github_name(s: &str) -> Option<String> {
    let mut parts = s.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    (parts.next().is_none()
        && [owner, repo].iter().all(|v| {
            !v.is_empty()
                && v.len() <= 100
                && v.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        }))
    .then(|| s.to_ascii_lowercase())
}

impl Candidate {
    fn identity(&self) -> Option<String> {
        (self.source.as_deref() == Some("github"))
            .then(|| github_name(&self.name))
            .flatten()
    }
    fn parent(&self) -> Option<String> {
        (self.identity().is_some() && self.data["fork"] == true)
            .then(|| self.data["parent"].as_str().and_then(github_name))
            .flatten()
    }
    fn evidence(&self, profiles: &[crate::config::Profile]) -> (u8, i64, i64) {
        // The old records have no component evidence. Keep their legacy total
        // ordering; absence isn't proof of irrelevance or zero utility.
        if !self.score["points"].is_object() {
            return (1, 0, 0);
        }
        let Some(profile) = profiles.iter().find(|p| p.id == self.profile) else {
            return (1, 0, 0);
        };
        let mut raw = crate::model::RawProject::new(
            self.source.as_deref().unwrap_or_default(),
            &self.name,
            "",
            "",
        );
        raw.fetched_at = self.last_seen;
        raw.data = self.data.clone();
        let current = profile.matches(&raw);
        // A historical README match can refer to an older rule or document.
        // Without verifying the current README, leave it unknown rather than
        // treating a stored rule label as fresh proof.
        let has_metadata = self.data["description"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
            || self.data["topics"]
                .as_array()
                .is_some_and(|a| !a.is_empty());
        let relevance = if current {
            2
        } else if has_metadata && profile.rules.is_empty() {
            0
        } else {
            1
        };
        let positive = |name: &str| {
            self.score["points"][name]
                .as_i64()
                .filter(|n| (1..=20).contains(n))
                .unwrap_or(0)
        };
        (relevance, positive("utility"), positive("novelty"))
    }
}

struct Ranked {
    row: Candidate,
    adjusted: i64,
    evidence: (u8, i64, i64),
    turn: usize,
    family: Option<String>,
}

pub(super) async fn picks(
    db: &mut PgConnection,
    day: NaiveDate,
    scope: &str,
    profiles: &[crate::config::Profile],
) -> sqlx::Result<Vec<i64>> {
    // Preserve the existing filters and choice of a single matching profile.
    // A rematch can remove a saved row's profile during the day. Keep its
    // position, but never admit unmatched new rows or bypass category filters.
    // Only transfer lightweight rank metadata, never README or analysis text.
    // Bound the candidate pool to 200 rows per profile and seen/unseen tier;
    // this is a reranker of the existing retrieval, not new global retrieval.
    let candidates: Vec<Candidate> = sqlx::query_as(
        "WITH candidates AS (
            SELECT p.id, coalesce(pr.id,'') AS profile, coalesce(pr.priority,1) AS priority, p.first_seen, p.last_seen,
                m.total::bigint AS total, m.growth::bigint AS growth, h.last_day, today.position,
                p.name, m.source,
                jsonb_build_object('description',p.current_data#>'{data,description}',
                'topics',p.current_data#>'{data,topics}','language',m.language,
                'created_at',p.current_data#>'{data,created_at}','sources',p.current_data#>'{data,sources}',
                'fork',p.current_data#>'{data,fork}','parent',p.current_data#>'{data,parent}') AS data,
                jsonb_build_object('points',p.score->'points') AS score,
                row_number() OVER (PARTITION BY pr.id,h.last_day IS NULL
                ORDER BY today.position NULLS LAST,h.last_day NULLS FIRST,m.total DESC,m.growth DESC NULLS LAST,p.first_seen DESC,p.id) AS pool_rank
            FROM projects p JOIN catalog_metadata m ON m.id=p.id
            LEFT JOIN LATERAL (
                SELECT f.id,coalesce((f.settings->>'priority')::int,1) AS priority FROM profiles f
                WHERE f.active AND f.id=ANY(p.matches) AND ($2='' OR f.id=$2)
                ORDER BY priority DESC,f.id LIMIT 1
            ) pr ON true
            LEFT JOIN recommendation_latest e ON e.project_id=p.id
            LEFT JOIN recommendation_days today ON today.project_id=p.id AND today.day=$1 AND today.scope=$2
            LEFT JOIN (SELECT project_id,max(day) AS last_day FROM recommendation_days WHERE day<=$1 GROUP BY project_id) h ON h.project_id=p.id
            WHERE coalesce(m.category,'') NOT IN ('небезопасный','не подходит','дубликат','заброшенный')
            AND (today.position IS NOT NULL OR (pr.id IS NOT NULL AND e.mark IS NULL))
        ) SELECT id,profile,priority,first_seen,last_seen,total,growth,last_day,position,name,source,data,score
          FROM candidates WHERE pool_rank<=200 OR position IS NOT NULL"
    ).bind(day).bind(scope).fetch_all(&mut *db).await?;

    // Follow explicit parent links within the candidate pool. A cycle or
    // missing identity is not evidence; never collapse different slugs based
    // on resemblance alone.
    let parents: HashMap<_, _> = candidates
        .iter()
        .filter_map(|r| Some((r.identity()?, r.parent()?)))
        .collect();
    let family = |r: &Candidate| {
        let mut name = r.identity()?;
        let mut seen = HashSet::new();
        while let Some(parent) = parents.get(&name) {
            if !seen.insert(name.clone()) {
                return None;
            }
            name = parent.clone();
        }
        Some(name)
    };
    let feedback = feedback::Feedback::load(db).await?;
    let mut ranked: Vec<_> = candidates
        .into_iter()
        .map(|row| Ranked {
            adjusted: row
                .total
                .saturating_add(feedback.adjustment(&row.profile, &row.data)),
            evidence: row.evidence(profiles),
            family: family(&row),
            row,
            turn: 0,
        })
        .collect();
    ranked.sort_by_key(|r| {
        (
            r.row.profile.clone(),
            r.row.last_day.is_some(),
            r.row.last_day,
            Reverse(r.evidence),
            Reverse(r.adjusted),
            Reverse(r.row.growth),
            Reverse(r.row.first_seen),
            r.row.id,
        )
    });
    let mut turns = HashMap::new();
    for r in &mut ranked {
        let turn = turns
            .entry((r.row.profile.clone(), r.row.last_day.is_some()))
            .or_insert(0);
        *turn += 1;
        r.turn = *turn;
    }
    ranked.sort_by_key(|r| {
        (
            r.row.position.unwrap_or(i16::MAX),
            r.row.last_day.is_some(),
            r.turn,
            r.row.last_day,
            Reverse(r.evidence),
            Reverse(r.adjusted.saturating_add(i64::from(r.row.priority))),
            Reverse(r.row.growth),
            Reverse(r.row.first_seen),
            r.row.id,
        )
    });
    let mut ids = Vec::with_capacity(10);
    let mut families = HashSet::new();
    // Preserve saved positions, even if an earlier policy selected relatives.
    for r in ranked.iter().filter(|r| r.row.position.is_some()) {
        if ids.len() == 10 {
            return Ok(ids);
        }
        ids.push(r.row.id);
        if let Some(family) = &r.family {
            families.insert(family.clone());
        }
    }
    // Prefer distinct documented families inside each history tier; do not
    // sacrifice unseen IDs when there aren't enough distinct families.
    for seen in [false, true] {
        let mut deferred = Vec::new();
        for r in ranked
            .iter()
            .filter(|r| r.row.position.is_none() && r.row.last_day.is_some() == seen)
        {
            if ids.len() == 10 {
                return Ok(ids);
            }
            if r.family
                .as_ref()
                .is_some_and(|f| !families.insert(f.clone()))
            {
                deferred.push(r.row.id);
            } else {
                ids.push(r.row.id);
            }
        }
        for id in deferred {
            if ids.len() == 10 {
                return Ok(ids);
            }
            ids.push(id);
        }
    }
    Ok(ids)
}
