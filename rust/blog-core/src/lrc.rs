use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    /// 毫秒时间戳（已应用 offset，非负）
    pub time_ms: u64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation: Option<String>,
}

fn parse_timestamp(raw: &str) -> Option<u64> {
    // [mm:ss] / [mm:ss.xx] / [mm:ss.xxx] / [mm:ss:xx]
    let mut parts = raw.splitn(2, ':');
    let min: u64 = parts.next()?.trim().parse().ok()?;
    let rest = parts.next()?;
    let mut sec_parts = rest.splitn(2, |c| c == '.' || c == ':');
    let sec: u64 = sec_parts.next()?.trim().parse().ok()?;
    let frac_ms = match sec_parts.next() {
        Some(frac) => {
            let digits: String = frac.chars().filter(|c| c.is_ascii_digit()).take(3).collect();
            if digits.is_empty() {
                0
            } else {
                let padded = format!("{digits:0<3}");
                padded.parse::<u64>().ok()?
            }
        }
        None => 0,
    };
    Some(min * 60_000 + sec * 1_000 + frac_ms)
}

fn read_offset_ms(text: &str) -> i64 {
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("[offset:") {
            if let Some(value) = rest.strip_suffix(']') {
                if let Ok(parsed) = value.trim().parse::<i64>() {
                    return parsed;
                }
            }
        }
    }
    0
}

/// 解析 LRC：支持一行多时间戳、[offset]、增强型 `<mm:ss.xx>` 逐词标签（解析时去掉标签）。
fn parse_timed(raw: &str) -> Vec<(u64, String)> {
    let offset = read_offset_ms(raw);
    let mut entries: Vec<(u64, String)> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut times: Vec<u64> = Vec::new();
        let mut rest = trimmed;
        while rest.starts_with('[') {
            let Some(close) = rest.find(']') else { break };
            let inner = &rest[1..close];
            if let Some(ts) = parse_timestamp(inner) {
                times.push(ts);
                rest = rest[close + 1..].trim_start();
            } else {
                // 元数据行 [ti:...] [ar:...] [offset:...]
                break;
            }
        }
        if times.is_empty() {
            continue;
        }
        // 去掉逐词标签 <mm:ss.xx>
        let mut text = String::with_capacity(rest.len());
        let mut chars = rest.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '<' {
                let mut probe = String::new();
                let mut closed = false;
                while let Some(&next) = chars.peek() {
                    chars.next();
                    if next == '>' {
                        closed = true;
                        break;
                    }
                    probe.push(next);
                }
                if !closed {
                    text.push('<');
                    text.push_str(&probe);
                }
            } else {
                text.push(c);
            }
        }
        let text = text.trim().to_string();
        if text.is_empty() {
            continue;
        }
        for time in times {
            let adjusted = (time as i64 + offset).max(0) as u64;
            entries.push((adjusted, text.clone()));
        }
    }
    entries.sort_by_key(|(time, _)| *time);
    entries
}

/// 合并原文与译文。译文有同时间戳（±80ms）优先对齐；无时间戳的纯文本译文按行号对应。
pub fn parse_lrc(original: &str, translation: &str) -> Vec<LyricLine> {
    let mut lines: Vec<LyricLine> = Vec::new();
    for (time_ms, text) in parse_timed(original) {
        if let Some(last) = lines.last_mut() {
            if last.time_ms == time_ms {
                last.text.push_str(" / ");
                last.text.push_str(&text);
                continue;
            }
        }
        lines.push(LyricLine {
            time_ms,
            text,
            translation: None,
        });
    }
    if lines.is_empty() {
        return lines;
    }
    let timed_translation = parse_timed(translation);
    if !timed_translation.is_empty() {
        let mut by_time: BTreeMap<u64, String> = BTreeMap::new();
        for (time, text) in timed_translation {
            by_time
                .entry(time)
                .and_modify(|existing| {
                    existing.push_str(" / ");
                    existing.push_str(&text);
                })
                .or_insert(text);
        }
        for line in lines.iter_mut() {
            if let Some((_, text)) = by_time
                .range(line.time_ms.saturating_sub(80)..=line.time_ms.saturating_add(80))
                .next()
            {
                line.translation = Some(text.clone());
            }
        }
    } else {
        let plain: Vec<&str> = translation
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('['))
            .collect();
        if plain.len() == lines.len() {
            for (line, text) in lines.iter_mut().zip(plain) {
                line.translation = Some(text.to_string());
            }
        }
    }
    lines
}

/// 给定播放时间，返回当前命中的歌词行索引（最后一个 time <= now 的行）。
pub fn active_line_index(lines: &[LyricLine], time_ms: u64) -> Option<usize> {
    if lines.is_empty() {
        return None;
    }
    let idx = lines.partition_point(|line| line.time_ms <= time_ms);
    idx.checked_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_timestamps_and_offset() {
        let raw = "[offset:500]\n[00:01.00][00:03.50]Hello\n[00:02.25]World\n";
        let lines = parse_lrc(raw, "");
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].time_ms, 1500);
        assert_eq!(lines[1].time_ms, 2750);
        assert_eq!(lines[2].time_ms, 4000);
        assert_eq!(lines[0].text, "Hello");
    }

    #[test]
    fn strips_word_timestamps() {
        let lines = parse_lrc("[00:01.00]<00:01.00>你<00:01.40>好", "");
        assert_eq!(lines[0].text, "你好");
    }

    #[test]
    fn aligns_timed_translation() {
        let original = "[00:01.00]Hello\n[00:05.00]World\n";
        let translation = "[00:01.05]你好\n[00:05.02]世界\n";
        let lines = parse_lrc(original, translation);
        assert_eq!(lines[0].translation.as_deref(), Some("你好"));
        assert_eq!(lines[1].translation.as_deref(), Some("世界"));
    }

    #[test]
    fn aligns_plain_translation_by_line() {
        let lines = parse_lrc("[00:01.00]A\n[00:02.00]B\n", "甲\n乙\n");
        assert_eq!(lines[0].translation.as_deref(), Some("甲"));
        assert_eq!(lines[1].translation.as_deref(), Some("乙"));
    }

    #[test]
    fn finds_active_line() {
        let lines = parse_lrc("[00:01.00]A\n[00:02.00]B\n", "");
        assert_eq!(active_line_index(&lines, 500), None);
        assert_eq!(active_line_index(&lines, 1000), Some(0));
        assert_eq!(active_line_index(&lines, 2500), Some(1));
    }
}
