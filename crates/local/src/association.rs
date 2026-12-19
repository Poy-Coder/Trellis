//! Bounded query expansion using an in-scope term/document graph.
//! A match must be explainable by disjoint spans. No out-of-scope corpus,
//! embedding service, or persistent corpus frequency statistics.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq)]
pub struct Link {
    pub index: usize,
    pub indirect: bool,
    pub terms: Vec<String>,
}
fn terms(s: &str) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    let lower = s.to_lowercase();
    for word in lower.split(|c: char| !c.is_ascii_alphabetic()) {
        if word.len() >= 3
            && !matches!(
                word,
                "the"
                    | "and"
                    | "with"
                    | "for"
                    | "was"
                    | "that"
                    | "this"
                    | "are"
                    | "have"
                    | "from"
                    | "has"
                    | "not"
                    | "use"
                    | "you"
                    | "can"
                    | "only"
                    | "all"
            )
        {
            result.insert(word.to_string());
        }
    }
    // Mask before windowing, otherwise fragments on either side of
    // a common word can accidentally count as two distinct anchors.
    let mut chinese = lower;
    for word in [
        "已经", "现在", "可以", "当前", "这个", "一个", "进行", "一下", "需要", "完成", "之前",
        "相关", "没有", "直接", "如果", "以上", "下面", "是否", "还是", "处理", "工作", "结果",
        "问题", "任务", "用户", "帮我", "通过", "测试", "检查", "修改", "支持", "确认", "情况",
        "内容", "功能", "继续", "不能", "保留", "全部", "正常", "验证", "使用", "重新", "就是",
        "同时", "目前", "这样", "然后", "应该", "发现",
    ] {
        if chinese.contains(word) {
            chinese = chinese.replace(word, " ");
        }
    }
    for span in chinese.split(|c: char| !('\u{3400}'..='\u{9fff}').contains(&c)) {
        let chars: Vec<_> = span.chars().collect();
        for len in 2..=5 {
            for w in chars.windows(len) {
                result.insert(w.iter().collect());
            }
        }
    }
    result
}
fn common(
    a: &str,
    b: &str,
    ta: &BTreeSet<String>,
    tb: &BTreeSet<String>,
    freq: &BTreeMap<&str, usize>,
    n: usize,
) -> (u32, Vec<String>) {
    let mut matches: Vec<_> = ta
        .intersection(tb)
        .filter_map(|w| {
            let df = *freq.get(w.as_str())?;
            if df > 2 && df * 2 > n {
                return None;
            }
            let idf = (((n + 1) as f64 / (df as f64 + 1.)).ln() * 100.) as u32 + 30;
            let len = w.chars().count().min(6) as u32;
            Some((std::cmp::Reverse(len), std::cmp::Reverse(idf), w))
        })
        .collect();
    matches.sort_unstable();
    let mut left = a.to_lowercase();
    let mut right = b.to_lowercase();
    let mut score = 0;
    let mut why = vec![];
    for (len, idf, w) in matches {
        if !left.contains(w) || !right.contains(w) {
            continue;
        }
        left = left.replace(w, " ");
        right = right.replace(w, " ");
        score += len.0 * idf.0;
        why.push(w.clone());
        if why.len() == 3 {
            break;
        }
    }
    (score, why)
}

/// Only openly shareable text can contribute new words. A legacy caption
/// may match caller-supplied words, but cannot be either end of a bridge.
pub fn related(query: &str, docs: &[String], shareable: &[bool]) -> Vec<Link> {
    if shareable.len() != docs.len() {
        return vec![];
    }
    let query = query.trim().to_lowercase();
    if query.chars().count() < 2 || docs.is_empty() {
        return vec![];
    }
    // Mirrored records must not corroborate one another or alter rarity.
    let mut seen = BTreeSet::new();
    let features: Vec<_> = docs
        .iter()
        .zip(shareable)
        .map(|(s, open)| {
            if seen.insert((s, open)) {
                terms(s)
            } else {
                BTreeSet::new()
            }
        })
        .collect();
    let mut freq = BTreeMap::new();
    for row in &features {
        for w in row {
            *freq.entry(w.as_str()).or_insert(0) += 1;
        }
    }
    let q = terms(&query);
    if q.is_empty() {
        return vec![];
    }
    let seeds: Vec<_> = docs
        .iter()
        .enumerate()
        .filter_map(|(i, d)| {
            (shareable[i] && !features[i].is_empty() && d.to_lowercase().contains(&query))
                .then_some(i)
        })
        .take(5)
        .collect();
    let mut ranked = vec![];
    for (i, doc) in docs.iter().enumerate() {
        if doc.to_lowercase().contains(&query) {
            continue;
        }
        if features[i].is_empty() {
            continue;
        }
        let (score, words) = common(&query, doc, &q, &features[i], &freq, seen.len());
        if words.len() >= 2
            || words.first().is_some_and(|s| {
                s.chars().count() >= 3
                    && s.chars().count() * 2 >= query.chars().count()
                    && freq.get(s.as_str()) == Some(&1)
            })
        {
            ranked.push((
                std::cmp::Reverse(score),
                Link {
                    index: i,
                    indirect: false,
                    terms: words,
                },
            ));
            continue;
        }
        if !shareable[i] {
            continue;
        }
        let mut best = (0, vec![]);
        for &s in &seeds {
            let (v, w) = common(&docs[s], doc, &features[s], &features[i], &freq, seen.len());
            // Three unrelated two-character fragments can look stronger
            // than a single concept. Require a longer anchor as well.
            if w.len() >= 2 && v > best.0 && w.iter().any(|s| s.chars().count() >= 3) {
                best = (v, w);
            }
        }
        if best.0 > 0 {
            ranked.push((
                std::cmp::Reverse(best.0 / 2),
                Link {
                    index: i,
                    indirect: true,
                    terms: best.1,
                },
            ));
        }
    }
    ranked.sort_by_key(|r| (r.1.indirect, r.0, r.1.index));
    ranked.into_iter().take(3).map(|r| r.1).collect()
}
/// One unobtrusive hint from the authorized excerpts. A full task brief
/// is less specific than a deliberate search, so require a longer anchor.
/// Do not silently pick a winner if several experiences look applicable.
pub fn suggest(brief: &str, docs: &[String]) -> Option<Link> {
    let brief = brief.trim();
    if !(4..=1200).contains(&brief.chars().count()) || docs.is_empty() {
        return None;
    }
    let input = terms(brief);
    let mut seen = BTreeSet::new();
    let mut candidate = None;
    for (index, doc) in docs.iter().enumerate() {
        if !seen.insert(doc) {
            continue;
        }
        let ts = terms(doc);
        let freq = ts.iter().map(|s| (s.as_str(), 1)).collect();
        let (_, matched) = common(brief, doc, &input, &ts, &freq, 1);
        let lengths: Vec<_> = matched.iter().map(|s| s.chars().count()).collect();
        if lengths
            .first()
            .is_some_and(|&n| n >= 4 || (n >= 3 && lengths.len() >= 2))
        {
            if candidate.is_some() {
                return None;
            }
            candidate = Some(Link {
                index,
                indirect: false,
                terms: matched,
            });
        }
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn auto_hints_abstain_when_ambiguous() {
        let d = vec!["按布景编号整理清单".into(), "布景编号由谁保管".into()];
        assert!(suggest("复核布景编号和道具", &d).is_none());
        assert!(suggest("复核布景编号和道具", &d[..1]).is_some());
        assert!(suggest("复核布景和道具", &d).is_none());
    }
    #[test]
    fn generic_short_fragments_do_not_bridge_unrelated_questions() {
        let docs = vec![
            "记忆隔离 先排查一下 应该复核范围 发现偏差".into(),
            "单独打开成品 检查一遍 应该复核画面 发现偏差".into(),
        ];
        assert!(related("记忆隔离", &docs, &[true, true]).is_empty());
        let docs = vec![
            "记忆隔离 查一 复核 偏差".into(),
            "检查一遍 复核样式 位置偏差".into(),
        ];
        assert!(related("记忆隔离", &docs, &[true, true]).is_empty());
    }
    #[test]
    fn a_bridge_must_be_visible_and_independently_supported() {
        let docs = vec![
            "舞台调度 布景编号 交接清单".to_owned(),
            "按布景编号分组 建立交接清单".into(),
            "本周调度工作已完成".into(),
        ];
        let found = related("舞台调度", &docs, &[true; 3]);
        assert!(related("舞台调度", &docs, &[false, true, true]).is_empty());
        assert!(related("舞台调度", &docs, &[true, false, true]).is_empty());
        assert_eq!(found.len(), 1);
        assert!(found[0].indirect && found[0].index == 1);
        assert!(related("舞台调度", &docs[1..], &[true; 2]).is_empty());
        assert!(related("检查结果", &docs, &[true; 3]).is_empty());
        assert!(related("布景清单编号", &docs, &[true; 3])
            .iter()
            .any(|r| r.index == 1 && !r.indirect));
    }
}
