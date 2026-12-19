//! Rank only the caller's already-authorized, newest-first slice.
//! No persistent index, no pathname, session caption or model-generated query.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

fn terms(s: &str) -> BTreeMap<String, usize> {
    let mut result = BTreeMap::new();
    let mut word = String::new();
    let mut last = None;
    for ch in s.chars().chain([' ']) {
        if ch.is_ascii_alphanumeric() {
            word.push(ch.to_ascii_lowercase());
        } else {
            if word.len() > 1 {
                *result.entry(word.clone()).or_default() += 1
            }
            word.clear();
        }
        if !ch.is_ascii() && ch.is_alphabetic() {
            if let Some(c) = last {
                *result.entry(format!("{c}{ch}")).or_default() += 1;
            }
            last = Some(ch);
        } else {
            last = None
        }
    }
    result
}
#[derive(Debug, PartialEq)]
pub struct Hit {
    pub index: usize,
    pub via: Option<usize>,
}

pub fn ranked(query: &str, docs: &[&str], limit: usize) -> Vec<Hit> {
    if docs.is_empty() || limit == 0 {
        return vec![];
    }
    let docs: Vec<_> = docs.iter().map(|d| terms(d)).collect();
    let mut df = BTreeMap::new();
    let mut lengths = vec![];
    for doc in &docs {
        lengths.push(doc.values().sum::<usize>() as f64);
        for term in doc.keys() {
            *df.entry(term).or_insert(0usize) += 1
        }
    }
    let n = docs.len() as f64;
    let avg = (lengths.iter().sum::<f64>() / n).max(1.);
    let informative = |t: &String| n < 6. || df.get(t).copied().unwrap_or(0) as f64 <= n * 0.6;
    let score = |i: usize, keys: &BTreeSet<&String>| {
        let mut hits = 0;
        let mut score = 0.;
        for (term, &count) in &docs[i] {
            if !keys.contains(term) || !informative(term) {
                continue;
            }
            hits += 1;
            let freq = df[term] as f64;
            let idf = ((n + 1.) / (freq + 0.5)).ln();
            let tf = count as f64;
            score += idf * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * lengths[i] / avg));
        }
        (score, hits)
    };
    let q = terms(query);
    let keys = q.keys().collect();
    let mut direct: Vec<_> = (0..docs.len())
        .map(|i| (i, score(i, &keys)))
        .filter(|(_, (_, hits))| *hits > 0)
        .collect();
    direct.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0));
    let mut out: Vec<_> = direct
        .iter()
        .take(limit)
        .map(|&(index, _)| Hit { index, via: None })
        .collect();
    // One additional, non-recursive lookup. Require two independent term
    // matches on both edges. Never displace the strongest direct evidence.
    if let Some(&(seed, (_, 2..))) = direct.first() {
        let rare = docs[seed]
            .keys()
            .filter(|t| !q.contains_key(*t) && df[t] <= 2.max(docs.len() / 5))
            .collect();
        let visited: BTreeSet<_> = direct.iter().map(|(i, _)| *i).collect();
        let mut best = 0.;
        let mut bridge = None;
        for i in 0..docs.len() {
            if visited.contains(&i) {
                continue;
            }
            let (v, hits) = score(i, &rare);
            if hits >= 2 && v > best {
                best = v;
                bridge = Some(i)
            }
        }
        if let Some(index) = bridge {
            out.insert(
                out.len().min(2),
                Hit {
                    index,
                    via: Some(seed),
                },
            );
            out.truncate(limit);
        }
    }
    out
}

// Neighboring turns supply context even when a correction has no lexical overlap.
pub fn shortlist(query: &str, docs: &[&str], adjacent: Option<usize>) -> Vec<usize> {
    let mut ids: Vec<_> = adjacent.filter(|&i| i < docs.len()).into_iter().collect();
    for h in ranked(query, docs, 4) {
        if !ids.contains(&h.index) {
            ids.push(h.index)
        }
    }
    ids.truncate(4);
    ids
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prior {
    pub text: String,
    pub neighbor: bool,
    pub anchored: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Probe {
    Work {
        current: String,
        prior: Vec<Prior>,
    },
    Rule {
        require: Operation,
        forbid: Operation,
    },
}
// Only a closed vocabulary may leave the local memory comparison.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Check,
    Verify,
    Keep,
    Save,
    Remove,
    Delete,
    Send,
    Upload,
    Publish,
    Archive,
    Share,
    Edit,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vote {
    #[serde(default)]
    pub follow: Option<usize>,
    #[serde(default)]
    pub project: Option<usize>,
    #[serde(default)]
    pub conflict: bool,
}
impl Vote {
    // Non-adjacent matches need independent lexical support. A repeated
    // sign-off shared by most of the pool is not evidence of continuity.
    pub fn grounded(mut self, case: &Probe) -> Self {
        if !self.valid(case) {
            return Self::default();
        }
        if let Probe::Work { current, prior } = case {
            let q = terms(current);
            let docs: Vec<_> = prior.iter().map(|v| terms(&v.text)).collect();
            let shared = |i: usize| {
                q.keys()
                    .filter(|k| {
                        docs[i].contains_key(*k)
                            && (docs.len() < 3
                                || docs.iter().filter(|d| d.contains_key(*k)).count() <= 2)
                    })
                    .count()
            };
            // For a distant link require a common contiguous phrase as well.
            // Unrelated clauses can have many scattered bigrams in common.
            let strong = |i: usize| {
                let previous = prior[i].text.to_lowercase();
                shared(i) >= 4
                    && current
                        .to_lowercase()
                        .chars()
                        .collect::<Vec<_>>()
                        .windows(4)
                        .any(|w| {
                            w.iter().all(|c| c.is_alphanumeric())
                                && previous.contains(&w.iter().collect::<String>())
                        })
            };
            self.follow = self.follow.filter(|&i| prior[i].neighbor || strong(i));
            self.project = self.project.filter(|&i| {
                if prior[i].neighbor {
                    shared(i) >= 2
                } else {
                    strong(i)
                }
            });
        }
        self
    }
    pub fn valid(&self, case: &Probe) -> bool {
        match case {
            Probe::Work { prior, .. } => {
                !self.conflict
                    && self.follow.is_none_or(|i| i < prior.len())
                    && self
                        .project
                        .is_none_or(|i| prior.get(i).is_some_and(|p| p.anchored))
            }
            Probe::Rule { .. } => self.follow.is_none() && self.project.is_none(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expands_rare_terms_once() {
        let docs = ["交付验收 蓝鲸清单", "蓝鲸清单 文档导出", "文档导出 其他"];
        assert_eq!(
            ranked("交付验收", &docs, 3),
            vec![
                Hit {
                    index: 0,
                    via: None
                },
                Hit {
                    index: 1,
                    via: Some(0)
                }
            ]
        );
        assert_eq!(shortlist("更换方案", &docs, Some(2)), vec![2]);
        assert!(ranked("更换方案", &docs, 2).is_empty());
    }
    #[test]
    fn shared_endings_do_not_identify_a_project() {
        let case = Probe::Work {
            current: "编辑申报书 完成后核验格式".into(),
            prior: ["年度计划", "市场情况", "收支统计"]
                .iter()
                .map(|v| Prior {
                    text: format!("{v} 完成后核验格式"),
                    neighbor: false,
                    anchored: true,
                })
                .collect(),
        };
        let vote = Vote {
            follow: Some(0),
            project: Some(0),
            conflict: false,
        }
        .grounded(&case);
        assert!(vote.follow.is_none() && vote.project.is_none());
    }
}
