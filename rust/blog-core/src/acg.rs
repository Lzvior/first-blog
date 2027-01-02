use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CountdownParts {
    pub days: u64,
    pub hours: u64,
    pub minutes: u64,
    pub seconds: u64,
    pub total_ms: u64,
}

/// 计算 `timezone` 时区中下一个 `hour:minute` 对应的 UTC 时刻。
/// 夏令时缺口（本地时间不存在）向后顺延一小时；重叠时间取较早一次。
pub fn next_daily_reset(
    timezone: &str,
    hour: u8,
    minute: u8,
    now: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    let tz = Tz::from_str(timezone).ok()?;
    let local_now = now.with_timezone(&tz);
    let hour = hour.min(23) as u32;
    let minute = minute.min(59) as u32;
    let base_date: NaiveDate = local_now.date_naive();
    for offset in 0..=2 {
        let date = base_date + Duration::days(offset);
        let naive = date.and_hms_opt(hour, minute, 0)?;
        let local = match tz.from_local_datetime(&naive) {
            chrono::LocalResult::Single(dt) => dt,
            chrono::LocalResult::Ambiguous(earlier, _later) => earlier,
            chrono::LocalResult::None => {
                let shifted = naive + Duration::hours(1);
                match tz.from_local_datetime(&shifted) {
                    chrono::LocalResult::Single(dt) => dt,
                    chrono::LocalResult::Ambiguous(earlier, _) => earlier,
                    chrono::LocalResult::None => continue,
                }
            }
        };
        let utc = local.with_timezone(&Utc);
        if utc > now {
            return Some(utc);
        }
    }
    None
}

pub fn countdown_parts(target: DateTime<Utc>, now: DateTime<Utc>) -> CountdownParts {
    let total_ms = (target - now).num_milliseconds().max(0) as u64;
    let total_seconds = total_ms / 1000;
    CountdownParts {
        days: total_seconds / 86_400,
        hours: (total_seconds % 86_400) / 3_600,
        minutes: (total_seconds % 3_600) / 60,
        seconds: total_seconds % 60,
        total_ms,
    }
}

/// 解析 RFC3339 或 `YYYY-MM-DD HH:MM`（按给定时区解释）为 UTC 时刻。
pub fn parse_schedule(value: &str, timezone: &str) -> Option<DateTime<Utc>> {
    let trimmed = value.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    let tz = Tz::from_str(timezone).ok()?;
    let naive = NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M")
        .or_else(|_| NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M"))
        .ok()?;
    match tz.from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => Some(dt.with_timezone(&Utc)),
        chrono::LocalResult::Ambiguous(a, _) => Some(a.with_timezone(&Utc)),
        chrono::LocalResult::None => None,
    }
}

pub fn utc_now() -> DateTime<Utc> {
    Utc::now()
}

pub fn weekday_label(date: &DateTime<Utc>) -> u32 {
    date.weekday().num_days_from_monday()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn next_reset_same_day() {
        let now = utc("2026-01-02T01:00:00Z"); // 上海 09:00
        let next = next_daily_reset("Asia/Shanghai", 4, 0, now).unwrap();
        // 上海 04:00 = UTC 前一日 20:00，已过；下一次是 UTC 2026-01-02T20:00Z
        assert_eq!(next, utc("2026-01-02T20:00:00Z"));
    }

    #[test]
    fn next_reset_rolls_to_next_day() {
        let now = utc("2026-01-02T20:30:00Z"); // 上海 1月3日 04:30
        let next = next_daily_reset("Asia/Shanghai", 4, 0, now).unwrap();
        assert_eq!(next, utc("2026-01-03T20:00:00Z"));
    }

    #[test]
    fn handles_dst_gap() {
        // 纽约 2026-03-08 02:30 不存在（夏令时跳变），顺延到 03:30 EDT = 07:30Z
        let now = utc("2026-03-08T05:00:00Z");
        let next = next_daily_reset("America/New_York", 2, 30, now).unwrap();
        assert_eq!(next, utc("2026-03-08T07:30:00Z"));
    }

    #[test]
    fn invalid_timezone_returns_none() {
        assert!(next_daily_reset("Not/AZone", 4, 0, utc("2026-01-01T00:00:00Z")).is_none());
    }

    #[test]
    fn countdown_fields() {
        let now = utc("2026-01-01T00:00:00Z");
        let target = utc("2026-01-02T02:03:04Z");
        let parts = countdown_parts(target, now);
        assert_eq!((parts.days, parts.hours, parts.minutes, parts.seconds), (1, 2, 3, 4));
    }
}
