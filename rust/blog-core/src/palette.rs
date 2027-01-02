/// 从 RGBA 像素提取五种主色（十六进制），算法与前端旧实现保持一致：
/// 通道按 24 量化、跳过近黑近白、按出现次数排序并按色距去重。
pub fn extract_palette(rgba: &[u8], _width: u32, _height: u32) -> Vec<String> {
    use std::collections::HashMap;
    fn channel(value: u8) -> u8 {
        (((value as f32 / 24.0).round() * 24.0).clamp(0.0, 255.0)) as u8
    }
    fn to_hex(r: u8, g: u8, b: u8) -> String {
        format!("#{r:02x}{g:02x}{b:02x}")
    }
    fn rgb(hex: &str) -> (i32, i32, i32) {
        (
            i32::from_str_radix(&hex[1..3], 16).unwrap_or(0),
            i32::from_str_radix(&hex[3..5], 16).unwrap_or(0),
            i32::from_str_radix(&hex[5..7], 16).unwrap_or(0),
        )
    }
    fn distance(a: &str, b: &str) -> f32 {
        let (ar, ag, ab) = rgb(a);
        let (br, bg, bb) = rgb(b);
        (((ar - br).pow(2) + (ag - bg).pow(2) + (ab - bb).pow(2)) as f32).sqrt()
    }
    let mut buckets: HashMap<(u8, u8, u8), u32> = HashMap::new();
    for pixel in rgba.chunks_exact(4) {
        if pixel[3] < 160 {
            continue;
        }
        let (r, g, b) = (channel(pixel[0]), channel(pixel[1]), channel(pixel[2]));
        let brightness = (r as u16 + g as u16 + b as u16) / 3;
        if brightness < 18 || brightness > 246 {
            continue;
        }
        *buckets.entry((r, g, b)).or_insert(0) += 1;
    }
    let mut sorted: Vec<((u8, u8, u8), u32)> = buckets.into_iter().collect();
    sorted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut palette: Vec<String> = Vec::new();
    for min_distance in [42.0_f32, 20.0_f32] {
        for ((r, g, b), _count) in &sorted {
            if palette.len() >= 5 {
                break;
            }
            let hex = to_hex(*r, *g, *b);
            if palette.iter().all(|existing| distance(existing, &hex) >= min_distance) {
                palette.push(hex);
            }
        }
    }
    palette
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_distinct_colors_and_skips_transparent() {
        let mut pixels = Vec::new();
        for _ in 0..10 {
            pixels.extend_from_slice(&[200, 40, 40, 255]);
        }
        for _ in 0..5 {
            pixels.extend_from_slice(&[40, 120, 200, 255]);
        }
        for _ in 0..30 {
            pixels.extend_from_slice(&[10, 10, 10, 255]); // 近黑跳过
        }
        for _ in 0..30 {
            pixels.extend_from_slice(&[0, 255, 0, 0]); // 透明跳过
        }
        let palette = extract_palette(&pixels, 75, 1);
        assert_eq!(palette.len(), 2);
        assert_eq!(palette[0], "#c03030");
        assert!(palette.contains(&"#3078c0".to_string()));
    }
}
