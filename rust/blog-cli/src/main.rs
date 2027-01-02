//! 构建期原生工具：
//! - `search-build <dist> <out>`：扫描 Astro 产物生成按语言划分的本地搜索索引
//! - `palette <image>`：提取五色板（JSON）
//! - `audio-probe <file>`：探测音频容器/编码/时长，拒绝伪装或损坏文件
//! - `typst <input.typ> <output.svg> [--root dir]`：调用固定版本 Typst CLI 输出 SVG

use blog_core::search::{build_index, SearchDoc, SearchSection};
use scraper::node::Node;
use scraper::{ElementRef, Html, Selector};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("search-build") => search_build(&args[1..]),
        Some("palette") => palette(&args[1..]),
        Some("audio-probe") => audio_probe(&args[1..]),
        Some("typst") => typst(&args[1..]),
        _ => Err("用法: blog-cli <search-build|palette|audio-probe|typst> ...".to_string()),
    };
    if let Err(err) = result {
        eprintln!("blog-cli: {err}");
        std::process::exit(1);
    }
}

// ───────────────────────── search-build ─────────────────────────

fn collect_text(node: &ego_tree::NodeRef<'_, Node>, out: &mut String) {
    match node.value() {
        Node::Text(text) => {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
                out.push_str(trimmed);
            }
        }
        Node::Element(element) => {
            let name = element.name();
            if matches!(name, "script" | "style" | "noscript" | "svg" | "pre" | "code" | "nav" | "button" | "template" | "textarea" | "select") {
                return;
            }
            if element.attr("data-pagefind-ignore").is_some()
                || element.attr("data-search-ignore").is_some()
                || element.attr("hidden").is_some()
                || element.attr("aria-hidden") == Some("true")
            {
                return;
            }
            for child in node.children() {
                collect_text(&child, out);
            }
        }
        _ => {}
    }
}

fn text_of(element: &ElementRef<'_>) -> String {
    let mut out = String::new();
    for child in element.children() {
        collect_text(&child, &mut out);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn text_of_node(node: &ego_tree::NodeRef<'_, Node>) -> String {
    let mut out = String::new();
    collect_text(node, &mut out);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_article(html: &str, url: &str) -> Option<SearchDoc> {
    let document = Html::parse_document(html);
    // 只索引明确标记为正文的页面（文章标题与 Markdown 正文容器），避免把归档/列表里的卡片重复收录。
    let body_selector = Selector::parse("[data-pagefind-body]").ok()?;
    let title_selector = Selector::parse("h1").ok()?;
    let meta_selector = Selector::parse("[data-search-meta]").ok()?;

    // 隐私弹窗等全局组件也可能带 data-pagefind-body；位于隐藏/忽略祖先中的正文容器不参与索引。
    fn has_ignored_ancestor(element: &ElementRef<'_>) -> bool {
        for ancestor in element.ancestors() {
            if let Node::Element(el) = ancestor.value() {
                if el.attr("data-pagefind-ignore").is_some()
                    || el.attr("data-search-ignore").is_some()
                    || el.attr("hidden").is_some()
                    || el.attr("aria-hidden") == Some("true")
                    || el.name() == "dialog"
                {
                    return true;
                }
                if let Some(class) = el.attr("class") {
                    if class.contains("privacy-body") || class.contains("privacy-modal") {
                        return true;
                    }
                }
            }
        }
        false
    }
    let bodies: Vec<ElementRef<'_>> = document
        .select(&body_selector)
        .filter(|element| !has_ignored_ancestor(element))
        .collect();
    if bodies.is_empty() {
        return None;
    }
    let title = document
        .select(&title_selector)
        .find(|h1| h1.value().attr("data-pagefind-meta") == Some("title"))
        .or_else(|| document.select(&title_selector).next())
        .map(|h1| text_of(&h1))
        .filter(|title| !title.is_empty())?;

    let mut category = String::new();
    let mut tags: Vec<String> = Vec::new();
    if let Some(meta) = document.select(&meta_selector).next() {
        if let Some(value) = meta.value().attr("data-category") {
            category = value.trim().to_string();
        }
        if let Some(value) = meta.value().attr("data-tags") {
            tags = value
                .split(',')
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .map(ToString::to_string)
                .collect();
        }
    }

    // 标题元素本身也是 data-pagefind-body，但它只用于标题；正文取其余 body 容器。
    let content_bodies: Vec<ElementRef<'_>> = bodies
        .into_iter()
        .filter(|element| element.value().name() != "h1")
        .collect();

    let mut sections: Vec<SearchSection> = Vec::new();
    let mut current = SearchSection {
        anchor: String::new(),
        heading: String::new(),
        text: String::new(),
    };
    fn walk(
        node: &ego_tree::NodeRef<'_, Node>,
        current: &mut SearchSection,
        sections: &mut Vec<SearchSection>,
    ) {
        if let Node::Element(element) = node.value() {
            let name = element.name();
            if is_ignored_element_el(element) {
                return;
            }
            if matches!(name, "h2" | "h3" | "h4") {
                let heading_text = text_of_node(node);
                if !heading_text.is_empty() {
                    if !current.text.is_empty() || !current.heading.is_empty() {
                        sections.push(std::mem::replace(
                            current,
                            SearchSection { anchor: String::new(), heading: String::new(), text: String::new() },
                        ));
                    }
                    current.anchor = element.attr("id").unwrap_or("").to_string();
                    current.heading = heading_text;
                    return;
                }
            }
            if matches!(name, "p" | "li" | "blockquote" | "td" | "th" | "figcaption" | "dd" | "dt") {
                let text = text_of_node(node);
                if !text.is_empty() {
                    if !current.text.is_empty() {
                        current.text.push('\n');
                    }
                    current.text.push_str(&text);
                }
                return;
            }
            for child in node.children() {
                walk(&child, current, sections);
            }
        }
    }
    fn is_ignored_element_el(element: &scraper::node::Element) -> bool {
        let name = element.name();
        matches!(name, "script" | "style" | "noscript" | "svg" | "pre" | "code" | "nav" | "button" | "template" | "textarea" | "select")
            || element.attr("data-pagefind-ignore").is_some()
            || element.attr("data-search-ignore").is_some()
            || element.attr("hidden").is_some()
            || element.attr("aria-hidden") == Some("true")
    }
    for body in &content_bodies {
        for child in body.children() {
            walk(&child, &mut current, &mut sections);
        }
    }
    if !current.text.is_empty() || !current.heading.is_empty() {
        sections.push(current);
    }
    sections.retain(|section| !section.text.is_empty() || !section.heading.is_empty());
    if sections.is_empty() {
        return None;
    }
    Some(SearchDoc {
        id: url.trim_matches('/').replace('/', "-"),
        url: url.to_string(),
        title,
        category,
        tags,
        sections,
    })
}

fn collect_html_files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            if matches!(name.as_str(), "pagefind" | "admin" | "_astro" | "assets" | "api" | "images" | "uploads") {
                continue;
            }
            collect_html_files(&path, out)?;
        } else if name == "index.html" || name.ends_with(".html") {
            out.push(path);
        }
    }
    Ok(())
}

fn search_build(args: &[String]) -> Result<(), String> {
    let dist = args.first().ok_or("search-build 需要 <dist> 与 <out>")?;
    let out_dir = args.get(1).ok_or("search-build 需要 <dist> 与 <out>")?;
    let dist = Path::new(dist);
    let out_dir = Path::new(out_dir);
    if !dist.is_dir() {
        return Err(format!("dist 目录不存在: {}", dist.display()));
    }
    fs::create_dir_all(out_dir).map_err(|err| format!("无法创建输出目录: {err}"))?;
    let mut files = Vec::new();
    collect_html_files(dist, &mut files).map_err(|err| format!("扫描 HTML 失败: {err}"))?;
    files.sort();
    let mut docs: Vec<SearchDoc> = Vec::new();
    let mut skipped = 0usize;
    for file in &files {
        let rel = file.strip_prefix(dist).unwrap_or(file);
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if rel_str == "404.html" || rel_str.starts_with("search/") || rel_str == "search.html" {
            continue;
        }
        let url = if rel_str == "index.html" {
            "/".to_string()
        } else if let Some(dir) = rel_str.strip_suffix("/index.html") {
            format!("/{dir}/")
        } else {
            format!("/{}", rel_str.trim_end_matches(".html"))
        };
        let Ok(html) = fs::read_to_string(file) else {
            skipped += 1;
            continue;
        };
        match parse_article(&html, &url) {
            Some(doc) => docs.push(doc),
            None => skipped += 1,
        }
    }
    let index = build_index("zh-CN", docs);
    let json = serde_json::to_string(&index).map_err(|err| format!("序列化索引失败: {err}"))?;
    let out_file = out_dir.join("zh-CN.json");
    fs::write(&out_file, &json).map_err(|err| format!("写入索引失败: {err}"))?;
    println!(
        "search index: {} docs, {} terms, {} bytes -> {} (skipped {})",
        index.docs.len(),
        index.terms.len(),
        json.len(),
        out_file.display(),
        skipped
    );
    Ok(())
}

// ───────────────────────── palette ─────────────────────────

fn palette(args: &[String]) -> Result<(), String> {
    let path = args.first().ok_or("palette 需要 <image>")?;
    let image = image::open(path).map_err(|err| format!("读取图片失败: {err}"))?;
    let rgba = image.to_rgba8();
    let colors = blog_core::palette::extract_palette(rgba.as_raw(), rgba.width(), rgba.height());
    println!("{}", serde_json::to_string(&colors).unwrap_or_else(|_| "[]".to_string()));
    Ok(())
}

// ───────────────────────── audio-probe ─────────────────────────

#[derive(Serialize)]
struct AudioProbe {
    playable: bool,
    format: String,
    codec: String,
    duration_ms: Option<u64>,
    sample_rate: Option<u32>,
    channels: Option<usize>,
    error: Option<String>,
}

fn audio_probe(args: &[String]) -> Result<(), String> {
    
    
    
    
    let path = args.first().ok_or("audio-probe 需要 <file>")?;
    let bytes = fs::read(path).map_err(|err| format!("打开文件失败: {err}"))?;
    let mut report = probe_bytes(&bytes, Path::new(path).extension().and_then(|e| e.to_str()));
    // 真实世界里存在 RIFF/WAVE 封装的 MP3（fmt tag 0x55）——浏览器能播，但 WAV demuxer 未必支持。
    if !report.playable {
        if let Some(wav) = probe_mp3_in_wav(&bytes) {
            report = wav;
        }
    }
    println!("{}", serde_json::to_string(&report).unwrap_or_else(|_| "{}".to_string()));
    if report.playable { Ok(()) } else { Err(report.error.unwrap_or_else(|| "音频不可播放".to_string())) }
}

fn probe_bytes(bytes: &[u8], hint_ext: Option<&str>) -> AudioProbe {
    use symphonia::core::formats::FormatOptions;
    use std::io::Cursor;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;
    let source = Cursor::new(bytes.to_vec());
    let mss = MediaSourceStream::new(Box::new(source), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = hint_ext {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe().format(
        &hint,
        mss,
        &FormatOptions { enable_gapless: true, ..Default::default() },
        &MetadataOptions::default(),
    );
    match probed {
        Ok(mut format) => {
            let track = format.format.default_track();
            let codec = track.map(|t| t.codec_params.codec.to_string()).unwrap_or_default();
            let sample_rate = track.and_then(|t| t.codec_params.sample_rate);
            let channels = track.and_then(|t| t.codec_params.channels).map(|c| c.count());
            let duration_ms = track
                .and_then(|t| t.codec_params.n_frames)
                .zip(sample_rate)
                .map(|(frames, rate)| (frames as u128 * 1000 / rate.max(1) as u128) as u64);
            let (track_id, codec_params) = match format.format.default_track() {
                Some(track) => (Some(track.id), track.codec_params.clone()),
                None => (None, Default::default()),
            };
            let mut decode_ok = track_id.is_some();
            if let Some(track_id) = track_id {
                match format.format.next_packet() {
                    Ok(packet) if packet.track_id() == track_id => {
                        match symphonia::default::get_codecs().make(&codec_params, &Default::default()) {
                            Ok(mut decoder) => {
                                if decoder.decode(&packet).is_err() {
                                    decode_ok = false;
                                }
                            }
                            Err(_) => decode_ok = false,
                        }
                    }
                    Ok(_) => {}
                    Err(_) => decode_ok = false,
                }
            }
            AudioProbe {
                playable: decode_ok,
                format: hint_ext.unwrap_or("unknown").to_lowercase(),
                codec,
                duration_ms,
                sample_rate,
                channels,
                error: if decode_ok { None } else { Some("无法解码音频帧".to_string()) },
            }
        }
        Err(err) => AudioProbe {
            playable: false,
            format: String::new(),
            codec: String::new(),
            duration_ms: None,
            sample_rate: None,
            channels: None,
            error: Some(err.to_string()),
        },
    }
}

fn probe_mp3_in_wav(bytes: &[u8]) -> Option<AudioProbe> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    // 解析 fmt 与 data chunk
    let mut offset = 12usize;
    let mut format_tag = 0u16;
    let mut byte_rate = 0u32;
    let mut data_range: Option<(usize, usize)> = None;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().ok()?) as usize;
        let body = offset + 8;
        if id == b"fmt " && body + 16 <= bytes.len() {
            format_tag = u16::from_le_bytes(bytes[body..body + 2].try_into().ok()?);
            byte_rate = u32::from_le_bytes(bytes[body + 8..body + 12].try_into().ok()?);
        } else if id == b"data" {
            let end = (body + size).min(bytes.len());
            data_range = Some((body, end));
            break;
        }
        offset = body + size + (size % 2);
    }
    let (start, end) = data_range?;
    // 0x0055 = MPEG Layer 3；0xFFFE 为 extensible，也可能承载 MP3
    if format_tag != 0x0055 && format_tag != 0xFFFE {
        return None;
    }
    let mut report = probe_bytes(&bytes[start..end], Some("mp3"));
    if report.playable && report.duration_ms.is_none() && byte_rate > 0 {
        report.duration_ms = Some(((end - start) as u64) * 1000 / byte_rate as u64);
    }
    if report.playable {
        report.format = "wav/mp3".to_string();
    }
    Some(report)
}

// ───────────────────────── typst ─────────────────────────

fn typst(args: &[String]) -> Result<(), String> {
    let input = args.first().ok_or("typst 需要 <input.typ> <output.svg>")?;
    let output = args.get(1).ok_or("typst 需要 <input.typ> <output.svg>")?;
    let root = args
        .iter()
        .position(|arg| arg == "--root")
        .and_then(|index| args.get(index + 1))
        .cloned();
    let binary = std::env::var("TYPST_BIN").unwrap_or_else(|_| "typst".to_string());
    let mut command = Command::new(&binary);
    command.arg("compile").arg(input).arg(output).arg("--format").arg("svg");
    if let Some(root) = root {
        command.arg("--root").arg(root);
    }
    let status = command
        .status()
        .map_err(|err| format!("无法启动 Typst（{binary}），请安装固定版本 Typst CLI 或设置 TYPST_BIN: {err}"))?;
    if !status.success() {
        return Err(format!("Typst 编译失败（exit={status}）"));
    }
    Ok(())
}
