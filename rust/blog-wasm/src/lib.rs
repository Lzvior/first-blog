//! 浏览器端 WASM 入口：把 blog-core 的纯逻辑暴露给 Svelte/TS。
//! 只导出计算与状态函数，不生成 DOM 或 Tailwind 类名。

use blog_core::{acg, crypto, lrc, music, palette, search};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

// ───────────────────────── 搜索 ─────────────────────────

#[wasm_bindgen]
pub fn search_query(index_json: &str, query: &str, limit: usize) -> Result<String, JsError> {
    let index: search::SearchIndex =
        serde_json::from_str(index_json).map_err(|err| JsError::new(&format!("invalid index: {err}")))?;
    let response = search::query_index(&index, query, limit);
    serde_json::to_string(&response).map_err(|err| JsError::new(&format!("serialize response: {err}")))
}

#[wasm_bindgen]
pub fn search_build_index(lang: &str, docs_json: &str) -> Result<String, JsError> {
    let docs: Vec<search::SearchDoc> =
        serde_json::from_str(docs_json).map_err(|err| JsError::new(&format!("invalid docs: {err}")))?;
    let index = search::build_index(lang, docs);
    serde_json::to_string(&index).map_err(|err| JsError::new(&format!("serialize index: {err}")))
}

#[wasm_bindgen]
pub fn search_tokenize(text: &str) -> String {
    serde_json::to_string(&search::tokenize(text)).unwrap_or_else(|_| "[]".to_string())
}

// ───────────────────────── 歌词 ─────────────────────────

#[wasm_bindgen]
pub fn lrc_parse(original: &str, translation: &str) -> String {
    serde_json::to_string(&lrc::parse_lrc(original, translation)).unwrap_or_else(|_| "[]".to_string())
}

#[wasm_bindgen]
pub fn lrc_active_index(lines_json: &str, time_ms: f64) -> i32 {
    let Ok(lines) = serde_json::from_str::<Vec<lrc::LyricLine>>(lines_json) else {
        return -1;
    };
    let time = if time_ms.is_finite() && time_ms > 0.0 { time_ms as u64 } else { 0 };
    lrc::active_line_index(&lines, time).map(|i| i as i32).unwrap_or(-1)
}

// ───────────────────────── 播放队列 ─────────────────────────

#[derive(Deserialize)]
pub struct QueueInput {
    pub len: usize,
    pub index: usize,
    pub mode: String,
}

#[derive(Serialize)]
pub struct QueueOutput {
    pub index: Option<usize>,
    pub mode: String,
}

fn mode_from_str(mode: &str) -> music::PlayMode {
    match mode {
        "one" => music::PlayMode::One,
        "random" => music::PlayMode::Random,
        _ => music::PlayMode::List,
    }
}

fn mode_to_str(mode: music::PlayMode) -> String {
    match mode {
        music::PlayMode::List => "list",
        music::PlayMode::One => "one",
        music::PlayMode::Random => "random",
    }
    .to_string()
}

#[wasm_bindgen]
pub fn music_queue_step(input_json: &str, action: &str, auto: bool, rand: f32) -> Result<String, JsError> {
    let input: QueueInput =
        serde_json::from_str(input_json).map_err(|err| JsError::new(&format!("invalid queue: {err}")))?;
    let mut queue = music::QueueState::new(input.len, mode_from_str(&input.mode));
    queue.index = input.index.min(input.len.saturating_sub(1));
    let index = match action {
        "next" => queue.next(auto, rand),
        "prev" => queue.prev(),
        "cycle" => {
            queue.cycle_mode();
            Some(queue.index)
        }
        _ => Some(queue.index),
    };
    let out = QueueOutput {
        index,
        mode: mode_to_str(queue.mode),
    };
    serde_json::to_string(&out).map_err(|err| JsError::new(&format!("serialize queue: {err}")))
}

#[wasm_bindgen]
pub fn music_eq_presets() -> String {
    serde_json::to_string(&music::EQ_PRESETS).unwrap_or_else(|_| "[]".to_string())
}

// ───────────────────────── ACG 时间 ─────────────────────────

#[derive(Serialize)]
pub struct ResetOutput {
    pub target_iso: Option<String>,
    pub days: u64,
    pub hours: u64,
    pub minutes: u64,
    pub seconds: u64,
    pub total_ms: u64,
}

#[wasm_bindgen]
pub fn acg_countdown(timezone: &str, hour: u8, minute: u8, now_ms: f64) -> String {
    let now = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(now_ms as i64)
        .unwrap_or_else(chrono::Utc::now);
    let target = acg::next_daily_reset(timezone, hour, minute, now);
    let output = match target {
        Some(target) => {
            let parts = acg::countdown_parts(target, now);
            ResetOutput {
                target_iso: Some(target.to_rfc3339()),
                days: parts.days,
                hours: parts.hours,
                minutes: parts.minutes,
                seconds: parts.seconds,
                total_ms: parts.total_ms,
            }
        }
        None => ResetOutput {
            target_iso: None,
            days: 0,
            hours: 0,
            minutes: 0,
            seconds: 0,
            total_ms: 0,
        },
    };
    serde_json::to_string(&output).unwrap_or_else(|_| "{}".to_string())
}

// ───────────────────────── 调色板 ─────────────────────────

#[wasm_bindgen]
pub fn palette_extract(rgba: &[u8], width: u32, height: u32) -> String {
    serde_json::to_string(&palette::extract_palette(rgba, width, height)).unwrap_or_else(|_| "[]".to_string())
}

// ───────────────────────── 加密 ─────────────────────────

#[wasm_bindgen]
pub fn encrypt_content(plaintext: &str, password: &str) -> Result<String, JsError> {
    crypto::encrypt_content(plaintext, password).map_err(|err| JsError::new(&err.to_string()))
}

#[wasm_bindgen]
pub fn decrypt_content(payload: &str, password: &str) -> Result<String, JsError> {
    crypto::decrypt_content(payload, password).map_err(|err| JsError::new(&err.to_string()))
}
