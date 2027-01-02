//! 本地搜索：中文二元组分词 + 拼音全拼/首字母 + 字段加权 BM25 + 无结果时的主题向量相关推荐。
//! 构建期由原生 CLI 生成索引，运行时由 WASM 在 Web Worker 中查询。

use pinyin::ToPinyin;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub const INDEX_VERSION: u32 = 1;
pub const FIELD_BODY: u8 = 0;
pub const FIELD_TITLE: u8 = 1;
pub const FIELD_HEADING: u8 = 2;
pub const FIELD_TAG: u8 = 3;
pub const FIELD_CATEGORY: u8 = 4;

fn field_weight(field: u8) -> f32 {
    match field {
        FIELD_TITLE => 3.5,
        FIELD_HEADING => 2.0,
        FIELD_TAG => 3.0,
        FIELD_CATEGORY => 1.5,
        _ => 1.0,
    }
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF | 0x3040..=0x30FF | 0xAC00..=0xD7AF)
}

fn flush_cjk(run: &[char], out: &mut Vec<String>) {
    if run.is_empty() {
        return;
    }
    for c in run {
        out.push(c.to_string());
    }
    if run.len() >= 2 {
        for pair in run.windows(2) {
            let mut token = String::new();
            token.push(pair[0]);
            token.push(pair[1]);
            out.push(token);
        }
    }
    // 拼音：全拼、首字母、以及相邻两字的拼音组合，让 "dongri" / "dryy" 都能命中。
    let pinyins: Vec<Option<(&'static str, &'static str)>> = run
        .iter()
        .map(|c| c.to_pinyin().map(|p| (p.plain(), p.first_letter())))
        .collect();
    if pinyins.iter().all(|p| p.is_some()) {
        let mut full = String::new();
        let mut initials = String::new();
        for (plain, initial) in pinyins.iter().flatten() {
            full.push_str(plain);
            initials.push_str(initial);
        }
        if !full.is_empty() {
            out.push(full);
        }
        if initials.len() >= 1 {
            out.push(initials);
        }
        if run.len() >= 2 {
            for pair in pinyins.windows(2) {
                if let (Some((a, _)), Some((b, _))) = (pair[0], pair[1]) {
                    out.push(format!("{a}{b}"));
                }
            }
        }
    }
}

/// 把一段文本切成可检索词项：CJK 单字/二元组/拼音，拉丁与数字按词切分并转小写。
pub fn tokenize(text: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut cjk_run: Vec<char> = Vec::new();
    let mut word = String::new();

    let flush_word = |word: &mut String, tokens: &mut Vec<String>| {
        if !word.is_empty() {
            tokens.push(std::mem::take(word));
        }
    };

    for ch in text.chars() {
        if is_cjk(ch) {
            flush_word(&mut word, &mut tokens);
            cjk_run.push(ch);
        } else if ch.is_alphanumeric() {
            if !cjk_run.is_empty() {
                flush_cjk(&cjk_run, &mut tokens);
                cjk_run.clear();
            }
            for lower in ch.to_lowercase() {
                word.push(lower);
            }
        } else {
            flush_word(&mut word, &mut tokens);
            if !cjk_run.is_empty() {
                flush_cjk(&cjk_run, &mut tokens);
                cjk_run.clear();
            }
        }
    }
    flush_word(&mut word, &mut tokens);
    if !cjk_run.is_empty() {
        flush_cjk(&cjk_run, &mut tokens);
    }
    tokens
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchSection {
    pub anchor: String,
    #[serde(default)]
    pub heading: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchDoc {
    pub id: String,
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub sections: Vec<SearchSection>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Posting {
    pub d: u32,
    pub s: u32,
    pub f: u8,
    pub tf: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchIndex {
    pub version: u32,
    pub lang: String,
    pub docs: Vec<SearchDoc>,
    pub terms: BTreeMap<String, Vec<Posting>>,
    pub lengths: Vec<u32>,
    pub avg_len: f32,
    /// 每篇文章的主题词向量（标题、标签、分类、小标题），用于无精确结果时的余弦相关推荐。
    pub vectors: Vec<Vec<(String, f32)>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub id: String,
    pub url: String,
    pub title: String,
    pub anchor: String,
    pub heading: String,
    pub snippet: String,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelatedHit {
    pub id: String,
    pub url: String,
    pub title: String,
    pub snippet: String,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResponse {
    pub query: String,
    pub exact: Vec<SearchHit>,
    pub related: Vec<RelatedHit>,
}

fn accumulate(map: &mut HashMap<(String, u32, u32, u8), u32>, text: &str, doc: u32, section: u32, field: u8) {
    for token in tokenize(text) {
        *map.entry((token, doc, section, field)).or_insert(0) += 1;
    }
}

fn normalize_vector(map: HashMap<String, f32>) -> Vec<(String, f32)> {
    let norm = map.values().map(|v| v * v).sum::<f32>().sqrt();
    if norm <= f32::EPSILON {
        return Vec::new();
    }
    let mut entries: Vec<(String, f32)> = map.into_iter().map(|(k, v)| (k, v / norm)).collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
}

pub fn build_index(lang: &str, docs: Vec<SearchDoc>) -> SearchIndex {
    let mut postings: HashMap<(String, u32, u32, u8), u32> = HashMap::new();
    let mut lengths: Vec<u32> = Vec::with_capacity(docs.len());
    let mut vectors: Vec<Vec<(String, f32)>> = Vec::with_capacity(docs.len());
    for (doc_index, doc) in docs.iter().enumerate() {
        let d = doc_index as u32;
        accumulate(&mut postings, &doc.title, d, 0, FIELD_TITLE);
        if !doc.category.is_empty() {
            accumulate(&mut postings, &doc.category, d, 0, FIELD_CATEGORY);
        }
        for tag in &doc.tags {
            accumulate(&mut postings, tag, d, 0, FIELD_TAG);
        }
        let mut body_len: u32 = 0;
        let mut topic: HashMap<String, f32> = HashMap::new();
        for token in tokenize(&doc.title) {
            *topic.entry(token).or_insert(0.0) += 2.0;
        }
        for token in tokenize(&doc.category) {
            *topic.entry(token).or_insert(0.0) += 1.0;
        }
        for tag in &doc.tags {
            for token in tokenize(tag) {
                *topic.entry(token).or_insert(0.0) += 2.0;
            }
        }
        for (section_index, section) in doc.sections.iter().enumerate() {
            let s = section_index as u32;
            if !section.heading.is_empty() {
                accumulate(&mut postings, &section.heading, d, s, FIELD_HEADING);
                for token in tokenize(&section.heading) {
                    *topic.entry(token).or_insert(0.0) += 1.0;
                }
            }
            let body_tokens = tokenize(&section.text);
            body_len += body_tokens.len() as u32;
            let mut counts: HashMap<String, u32> = HashMap::new();
            for token in body_tokens {
                *counts.entry(token).or_insert(0) += 1;
            }
            for (token, tf) in counts {
                *postings.entry((token, d, s, FIELD_BODY)).or_insert(0) += tf;
            }
        }
        lengths.push(body_len.max(1));
        vectors.push(normalize_vector(topic));
    }
    let mut terms: BTreeMap<String, Vec<Posting>> = BTreeMap::new();
    for ((token, d, s, f), tf) in postings {
        terms.entry(token).or_default().push(Posting { d, s, f, tf });
    }
    let total: u64 = lengths.iter().map(|l| *l as u64).sum();
    let avg_len = if lengths.is_empty() { 1.0 } else { (total as f32 / lengths.len() as f32).max(1.0) };
    SearchIndex {
        version: INDEX_VERSION,
        lang: lang.to_string(),
        docs,
        terms,
        lengths,
        avg_len,
        vectors,
    }
}

fn make_snippet(text: &str, needles: &[String]) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= 160 {
        return text.to_string();
    }
    let lower = text.to_lowercase();
    let byte_pos = needles
        .iter()
        .filter(|needle| !needle.is_empty())
        .filter_map(|needle| lower.find(needle.as_str()))
        .min();
    let char_pos = match byte_pos {
        Some(byte) => lower[..byte].chars().count().saturating_sub(36),
        None => 0,
    };
    let end = (char_pos + 150).min(chars.len());
    let mut snippet: String = chars[char_pos..end].iter().collect();
    if char_pos > 0 {
        snippet.insert_str(0, "…");
    }
    if end < chars.len() {
        snippet.push('…');
    }
    snippet
}

/// 轻量同义词簇：只用于“精确检索无结果”时的相关推荐，不参与 BM25 精确匹配。
const SYNONYM_CLUSTERS: &[&[&str]] = &[
    &["音乐", "歌单", "播放器", "music", "song", "playlist"],
    &["冬日", "冬天", "雪", "冬季", "winter", "snow"],
    &["相册", "画册", "图片", "插画", "画廊", "gallery", "photo"],
    &["搜索", "检索", "查找", "search"],
    &["游戏", "番剧", "追番", "动漫", "acg", "anime", "game"],
    &["友链", "朋友", "链接", "friend", "links"],
    &["主题", "样式", "设计", "theme", "design"],
    &["后台", "管理", "admin", "backend"],
    &["加密", "密码", "encrypt", "password"],
];

fn expand_related_tokens(tokens: &[String]) -> Vec<String> {
    let mut expanded: Vec<String> = tokens.to_vec();
    for token in tokens {
        for cluster in SYNONYM_CLUSTERS {
            let hit = cluster
                .iter()
                .any(|member| member.eq_ignore_ascii_case(token.as_str()) || tokenize(member).iter().any(|t| t == token));
            if !hit {
                continue;
            }
            for member in cluster.iter() {
                for related in tokenize(member) {
                    if !expanded.contains(&related) {
                        expanded.push(related);
                    }
                }
            }
        }
    }
    expanded
}

fn related_docs(index: &SearchIndex, tokens: &[String], limit: usize) -> Vec<RelatedHit> {
    let tokens = &expand_related_tokens(tokens);
    let mut query_vector: HashMap<String, f32> = HashMap::new();
    for token in tokens {
        *query_vector.entry(token.clone()).or_insert(0.0) += 1.0;
    }
    let query = normalize_vector(query_vector);
    if query.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(usize, f32)> = Vec::new();
    for (doc_index, vector) in index.vectors.iter().enumerate() {
        let mut score = 0.0_f32;
        for (term, q_weight) in &query {
            if let Ok(pos) = vector.binary_search_by(|(k, _)| k.as_str().cmp(term.as_str())) {
                score += q_weight * vector[pos].1;
            }
        }
        if score > 0.0 {
            scored.push((doc_index, score));
        }
    }
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(limit);
    scored
        .into_iter()
        .filter_map(|(doc_index, score)| {
            let doc = index.docs.get(doc_index)?;
            let snippet = doc
                .sections
                .first()
                .map(|section| make_snippet(&section.text, &[]))
                .unwrap_or_default();
            Some(RelatedHit {
                id: doc.id.clone(),
                url: doc.url.clone(),
                title: doc.title.clone(),
                snippet,
                score,
            })
        })
        .collect()
}

pub fn query_index(index: &SearchIndex, query: &str, limit: usize) -> SearchResponse {
    let trimmed = query.trim();
    let tokens = tokenize(trimmed);
    let mut response = SearchResponse {
        query: trimmed.to_string(),
        exact: Vec::new(),
        related: Vec::new(),
    };
    if tokens.is_empty() || index.docs.is_empty() {
        return response;
    }
    let limit = limit.max(1);
    let n = index.docs.len() as f32;
    let k1 = 1.2_f32;
    let b = 0.75_f32;
    // (doc, section) -> (score, matched tokens)
    let mut section_scores: HashMap<(u32, u32), (f32, Vec<String>)> = HashMap::new();
    let mut seen_tokens: Vec<String> = Vec::new();
    for token in &tokens {
        if seen_tokens.contains(token) {
            continue;
        }
        seen_tokens.push(token.clone());
        let mut matched_terms: Vec<(&String, &Vec<Posting>)> = Vec::new();
        if let Some(postings) = index.terms.get(token) {
            matched_terms.push((token, postings));
        }
        // 前缀匹配：处理首字母（dryy → dryyw）与拼音前缀（dongri → dongriyinyuewu）
        for (term, postings) in index.terms.range(token.clone()..) {
            if !term.starts_with(token.as_str()) {
                break;
            }
            if term == token {
                continue;
            }
            matched_terms.push((term, postings));
            if matched_terms.len() >= 64 {
                break;
            }
        }
        for (term, postings) in matched_terms {
            let df = postings
                .iter()
                .map(|p| p.d)
                .collect::<std::collections::BTreeSet<_>>()
                .len() as f32;
            let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
            let prefix_penalty = if term == token { 1.0 } else { 0.55 };
            for posting in postings {
                let len = *index.lengths.get(posting.d as usize).unwrap_or(&1) as f32;
                let tf = posting.tf as f32;
                let norm = k1 * (1.0 - b + b * len / index.avg_len);
                let score = idf * field_weight(posting.f) * prefix_penalty * (tf * (k1 + 1.0)) / (tf + norm);
                let entry = section_scores
                    .entry((posting.d, posting.s))
                    .or_insert((0.0, Vec::new()));
                entry.0 += score;
                if !entry.1.contains(token) {
                    entry.1.push(token.clone());
                }
            }
        }
    }
    let mut best_per_doc: HashMap<u32, ((u32, u32), f32, Vec<String>)> = HashMap::new();
    for ((d, s), (score, matched)) in section_scores {
        let replace = match best_per_doc.get(&d) {
            Some((_, best, _)) => score > *best,
            None => true,
        };
        if replace {
            best_per_doc.insert(d, ((d, s), score, matched));
        }
    }
    let mut ranked: Vec<(u32, u32, f32, Vec<String>)> = best_per_doc
        .into_values()
        .map(|((d, s), score, matched)| (d, s, score, matched))
        .collect();
    ranked.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    ranked.truncate(limit);
    for (d, s, score, matched) in ranked {
        let Some(doc) = index.docs.get(d as usize) else { continue };
        let section = doc.sections.get(s as usize);
        response.exact.push(SearchHit {
            id: doc.id.clone(),
            url: doc.url.clone(),
            title: doc.title.clone(),
            anchor: section.map(|x| x.anchor.clone()).unwrap_or_default(),
            heading: section.map(|x| x.heading.clone()).unwrap_or_default(),
            snippet: section
                .map(|x| make_snippet(&x.text, &matched))
                .unwrap_or_default(),
            score,
        });
    }
    if response.exact.is_empty() {
        response.related = related_docs(index, &tokens, limit);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_docs() -> Vec<SearchDoc> {
        vec![
            SearchDoc {
                id: "winter-music".into(),
                url: "/posts/winter-music/".into(),
                title: "冬日音乐屋".into(),
                category: "生活".into(),
                tags: vec!["音乐".into(), "冬天".into()],
                sections: vec![
                    SearchSection { anchor: "intro".into(), heading: "序".into(), text: "把喜欢的声音收进冬日音乐屋。".into() },
                    SearchSection { anchor: "eq".into(), heading: "均衡".into(), text: "三段均衡器让低频更温暖。".into() },
                ],
            },
            SearchDoc {
                id: "astro-notes".into(),
                url: "/posts/astro-notes/".into(),
                title: "Astro 与 Svelte 笔记".into(),
                category: "技术".into(),
                tags: vec!["Astro".into(), "Svelte".into()],
                sections: vec![
                    SearchSection { anchor: "swup".into(), heading: "换页".into(), text: "Swup 让站内导航保持播放器不断播。".into() },
                ],
            },
        ]
    }

    #[test]
    fn tokenizes_chinese_bigrams_and_pinyin() {
        let tokens = tokenize("冬日音乐");
        assert!(tokens.contains(&"冬".to_string()));
        assert!(tokens.contains(&"冬日".to_string()));
        assert!(tokens.contains(&"dongri".to_string()));
        assert!(tokens.contains(&"dryl".to_string()));
    }

    #[test]
    fn chinese_query_hits_expected_section() {
        let index = build_index("zh-CN", sample_docs());
        let result = query_index(&index, "低频", 5);
        assert_eq!(result.exact.len(), 1);
        assert_eq!(result.exact[0].anchor, "eq");
        assert!(result.related.is_empty());
    }

    #[test]
    fn pinyin_full_and_initials_hit() {
        let index = build_index("zh-CN", sample_docs());
        let full = query_index(&index, "dongri", 5);
        assert_eq!(full.exact.first().map(|h| h.id.as_str()), Some("winter-music"));
        let initials = query_index(&index, "dryl", 5);
        assert_eq!(initials.exact.first().map(|h| h.id.as_str()), Some("winter-music"));
    }

    #[test]
    fn latin_query_hits() {
        let index = build_index("zh-CN", sample_docs());
        let result = query_index(&index, "swup", 5);
        assert_eq!(result.exact.first().map(|h| h.id.as_str()), Some("astro-notes"));
    }

    #[test]
    fn no_exact_hits_returns_related() {
        let index = build_index("zh-CN", sample_docs());
        // "music" 未出现在任何文档中 → 无精确命中，但同义词簇把它关联到"音乐"主题
        let none = query_index(&index, "music", 5);
        assert!(none.exact.is_empty());
        assert_eq!(none.related.first().map(|h| h.id.as_str()), Some("winter-music"));
    }

    #[test]
    fn index_json_round_trip() {
        let index = build_index("zh-CN", sample_docs());
        let json = serde_json::to_string(&index).unwrap();
        let parsed: SearchIndex = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.docs.len(), 2);
        assert_eq!(parsed.terms.len(), index.terms.len());
    }
}
