//! 博客领域核心：与浏览器、Node、Axum 无关的纯 Rust 逻辑。
//! 同一份实现同时供 `blog-wasm`（浏览器）、`blog-cli`（构建期）与 `blogd`（后台）使用。

pub mod acg;
pub mod crypto;
pub mod lrc;
pub mod music;
pub mod palette;
pub mod search;

pub use acg::{countdown_parts, next_daily_reset, CountdownParts};
pub use lrc::{parse_lrc, LyricLine};
pub use music::{EqPreset, PlayMode, QueueState};
pub use palette::extract_palette;
pub use search::{build_index, query_index, RelatedHit, SearchDoc, SearchHit, SearchIndex, SearchResponse, SearchSection};
