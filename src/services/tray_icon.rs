use tauri::image::Image;

/// Renders a crisp 32x32 RGBA rounded badge showing battery percentage for the Windows system tray.
pub fn create_battery_icon(percent: i32, online: bool, charging: bool) -> Image<'static> {
    const W: usize = 32;
    const H: usize = 32;
    let mut rgba = vec![0u8; W * H * 4];

    let bg: [u8; 3] = if !online || percent < 0 {
        [75, 85, 99]
    } else if charging {
        [14, 165, 233]
    } else if percent >= 50 {
        [22, 163, 74]
    } else if percent >= 20 {
        [234, 179, 8]
    } else {
        [220, 38, 38]
    };

    // Draw rounded rectangle (x: 1..31, y: 3..29, radius: 6) with smooth AA edges
    let (x0, y0, x1, y1, r) = (1.0f32, 3.0f32, 31.0f32, 29.0f32, 6.0f32);
    for y in 0..H {
        for x in 0..W {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let cx = px.clamp(x0 + r, x1 - r);
            let cy = py.clamp(y0 + r, y1 - r);
            let dist = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - r;
            let alpha = (0.5 - dist).clamp(0.0, 1.0);
            if alpha > 0.0 {
                let idx = (y * W + x) * 4;
                rgba[idx] = bg[0];
                rgba[idx + 1] = bg[1];
                rgba[idx + 2] = bg[2];
                rgba[idx + 3] = (alpha * 255.0).round() as u8;
            }
        }
    }

    let text = if !online || percent < 0 {
        "--".to_string()
    } else if percent >= 100 {
        "99".to_string()
    } else {
        percent.max(0).to_string()
    };

    // 5x7 crisp bitmap font scaled 2x -> 10x14 per glyph, 2px gap
    let chars: Vec<char> = text.chars().collect();
    let scale = 2usize;
    let glyph_w = 5 * scale;
    let glyph_h = 7 * scale;
    let gap = 2usize;
    let total_w = chars.len() * glyph_w + chars.len().saturating_sub(1) * gap;
    let start_x = (W.saturating_sub(total_w)) / 2;
    let start_y = (H.saturating_sub(glyph_h)) / 2;

    for (ci, ch) in chars.iter().enumerate() {
        let rows = glyph_5x7(*ch);
        let ox = start_x + ci * (glyph_w + gap);
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits & (1 << (4 - rx))) != 0 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px = ox + rx * scale + sx;
                            let py = start_y + ry * scale + sy;
                            if px < W && py < H {
                                let idx = (py * W + px) * 4;
                                rgba[idx] = 255;
                                rgba[idx + 1] = 255;
                                rgba[idx + 2] = 255;
                                rgba[idx + 3] = 255;
                            }
                        }
                    }
                }
            }
        }
    }

    Image::new_owned(rgba, W as u32, H as u32)
}

fn glyph_5x7(c: char) -> [u8; 7] {
    match c {
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        _ => [0; 7],
    }
}
