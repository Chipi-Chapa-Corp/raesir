use gpui::RenderImage;
use image_codec::{DynamicImage, ImageFormat, Rgba, RgbaImage, imageops};
use raesir_backend::game_sessions::{YearInReview, format_duration, format_hours};
use std::path::Path;

pub(crate) const CARD_WIDTH: u32 = 1200;
pub(crate) const CARD_HEIGHT: u32 = 675;

pub(crate) fn extract_rgba(image: &RenderImage) -> Option<RgbaImage> {
    let size = image.size(0);
    let mut bytes = image.as_bytes(0)?.to_vec();
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, bytes)
}

pub(crate) fn render_share_card(review: &YearInReview, cover: Option<&RgbaImage>) -> RgbaImage {
    let mut canvas = build_background(cover);

    let panel_x = 48;
    let panel_y = 44;
    let panel_w = CARD_WIDTH - 96;
    let panel_h = CARD_HEIGHT - 88;
    fill_rounded_rect(
        &mut canvas,
        panel_x,
        panel_y,
        panel_w,
        panel_h,
        28,
        Rgba([16, 20, 18, 208]),
    );
    stroke_rounded_rect(
        &mut canvas,
        panel_x,
        panel_y,
        panel_w,
        panel_h,
        28,
        Rgba([255, 255, 255, 38]),
    );

    let has_cover = cover.is_some();
    let content_x = panel_x + 48;
    let content_w = if has_cover {
        panel_w - 96 - 236
    } else {
        panel_w - 96
    };

    if let Some(cover_img) = cover {
        let thumb_w = 204;
        let thumb_h = 306;
        let thumb_x = panel_x + panel_w - 48 - thumb_w;
        let thumb_y = panel_y + 52;
        fill_rounded_rect(
            &mut canvas,
            thumb_x - 4,
            thumb_y + 8,
            thumb_w + 8,
            thumb_h + 8,
            18,
            Rgba([0, 0, 0, 110]),
        );
        let resized = DynamicImage::ImageRgba8(cover_img.clone())
            .resize_to_fill(thumb_w, thumb_h, imageops::FilterType::Lanczos3)
            .into_rgba8();
        blit_rounded(&mut canvas, &resized, thumb_x, thumb_y, 16);
        stroke_rounded_rect(
            &mut canvas,
            thumb_x,
            thumb_y,
            thumb_w,
            thumb_h,
            16,
            Rgba([255, 255, 255, 52]),
        );
    }

    draw_text(
        &mut canvas,
        content_x,
        panel_y + 44,
        2,
        Rgba([159, 244, 188, 255]),
        &format!("RAESIR - {} YEAR IN REVIEW", review.year),
    );

    let hero = format_hours(review.total_seconds).to_ascii_uppercase();
    draw_text(
        &mut canvas,
        content_x,
        panel_y + 82,
        6,
        Rgba([240, 248, 243, 255]),
        &hero,
    );

    let summary_line = format!(
        "{} SESSIONS  |  {} GAMES  |  {} ACTIVE DAYS  |  {}D STREAK",
        review.session_count,
        review.unique_games,
        review.active_days,
        review.longest_streak_days
    );
    draw_text(
        &mut canvas,
        content_x,
        panel_y + 148,
        2,
        Rgba([170, 189, 180, 255]),
        &summary_line,
    );

    let mut y = panel_y + 206;
    draw_text(
        &mut canvas,
        content_x,
        y,
        2,
        Rgba([200, 218, 209, 255]),
        "TOP GAMES",
    );
    y += 30;

    let max_secs = review
        .top_games
        .first()
        .map_or(1, |g| g.total_seconds.max(1));
    let bar_w = content_w.saturating_sub(24);
    for (idx, game) in review.top_games.iter().take(5).enumerate() {
        let title = truncate_ascii(&game.title, 34);
        let dur = format_duration(game.total_seconds).to_ascii_uppercase();
        let label = format!("{}. {}", idx + 1, title);
        draw_text(
            &mut canvas,
            content_x,
            y,
            2,
            Rgba([240, 248, 243, 255]),
            &label,
        );
        let dur_w = measure_text(&dur, 2);
        let dur_x = content_x + bar_w.saturating_sub(dur_w);
        draw_text(
            &mut canvas,
            dur_x,
            y,
            2,
            Rgba([159, 244, 188, 255]),
            &dur,
        );
        y += 22;
        fill_rounded_rect(&mut canvas, content_x, y, bar_w, 12, 6, Rgba([255, 255, 255, 24]));
        let fill_w = ((game.total_seconds as f32 / max_secs as f32) * bar_w as f32)
            .round()
            .clamp(12., bar_w as f32) as u32;
        fill_rounded_rect(
            &mut canvas,
            content_x,
            y,
            fill_w,
            12,
            6,
            if idx == 0 {
                Rgba([159, 244, 188, 255])
            } else {
                Rgba([145, 216, 178, 200])
            },
        );
        y += 30;
    }

    if review.top_games.is_empty() {
        draw_text(
            &mut canvas,
            content_x,
            y + 8,
            2,
            Rgba([170, 189, 180, 255]),
            "NO SESSIONS RECORDED THIS YEAR YET",
        );
    }

    let footer_y = panel_y + panel_h - 68;
    if let Some(target) = review.goal_target {
        let goal_text = format!(
            "{} BEATEN GOAL: {} / {}",
            review.year, review.beaten_count, target
        );
        draw_text(
            &mut canvas,
            content_x,
            footer_y,
            2,
            Rgba([200, 218, 209, 255]),
            &goal_text,
        );
        let progress_y = footer_y + 24;
        fill_rounded_rect(
            &mut canvas,
            content_x,
            progress_y,
            panel_w - 96,
            10,
            5,
            Rgba([255, 255, 255, 24]),
        );
        let pct = (review.beaten_count as f32 / target.max(1) as f32).clamp(0., 1.);
        let fill_w = (pct * (panel_w - 96) as f32).round() as u32;
        if fill_w > 0 {
            fill_rounded_rect(
                &mut canvas,
                content_x,
                progress_y,
                fill_w.max(10),
                10,
                5,
                Rgba([159, 244, 188, 255]),
            );
        }
    } else if let Some((month, secs)) = &review.peak_month {
        let footer = format!(
            "PEAK MONTH: {} ({})  |  {}",
            month.to_ascii_uppercase(),
            format_duration(*secs).to_ascii_uppercase(),
            review.time_of_day_label.to_ascii_uppercase()
        );
        draw_text(
            &mut canvas,
            content_x,
            footer_y + 12,
            2,
            Rgba([170, 189, 180, 255]),
            &footer,
        );
    }

    canvas
}

pub(crate) fn save_share_card(
    path: &Path,
    review: &YearInReview,
    cover: Option<&RgbaImage>,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let image = render_share_card(review, cover);
    image
        .save_with_format(path, ImageFormat::Png)
        .map_err(|e| format!("Could not save share card: {e}"))
}

fn build_background(cover: Option<&RgbaImage>) -> RgbaImage {
    let mut bg = if let Some(cover) = cover {
        let small = DynamicImage::ImageRgba8(cover.clone())
            .resize_to_fill(160, 90, imageops::FilterType::Triangle)
            .into_rgba8();
        let blurred = imageops::fast_blur(&small, 12.);
        DynamicImage::ImageRgba8(blurred)
            .resize_exact(CARD_WIDTH, CARD_HEIGHT, imageops::FilterType::Triangle)
            .into_rgba8()
    } else {
        RgbaImage::from_fn(CARD_WIDTH, CARD_HEIGHT, |x, y| {
            let fx = x as f32 / CARD_WIDTH as f32;
            let fy = y as f32 / CARD_HEIGHT as f32;
            let r = (14. + 22. * (1. - fx) * (1. - fy)) as u8;
            let g = (28. + 46. * (1. - fx) * (1. - fy * 0.6)) as u8;
            let b = (24. + 32. * (1. - fy)) as u8;
            Rgba([r, g, b, 255])
        })
    };

    for y in 0..CARD_HEIGHT {
        let t = y as f32 / CARD_HEIGHT as f32;
        let alpha = (0.35 + 0.42 * t).clamp(0., 0.85);
        for x in 0..CARD_WIDTH {
            let p = bg.get_pixel_mut(x, y);
            p.0[0] = ((p.0[0] as f32) * (1. - alpha) + 8. * alpha) as u8;
            p.0[1] = ((p.0[1] as f32) * (1. - alpha) + 13. * alpha) as u8;
            p.0[2] = ((p.0[2] as f32) * (1. - alpha) + 10. * alpha) as u8;
            p.0[3] = 255;
        }
    }
    bg
}

fn blend_pixel(dst: &mut Rgba<u8>, src: Rgba<u8>) {
    let sa = src.0[3] as f32 / 255.;
    let inv = 1. - sa;
    dst.0[0] = (src.0[0] as f32 * sa + dst.0[0] as f32 * inv).round() as u8;
    dst.0[1] = (src.0[1] as f32 * sa + dst.0[1] as f32 * inv).round() as u8;
    dst.0[2] = (src.0[2] as f32 * sa + dst.0[2] as f32 * inv).round() as u8;
    dst.0[3] = 255;
}

fn inside_rounded_rect(x: u32, y: u32, rx: u32, ry: u32, rw: u32, rh: u32, radius: u32) -> bool {
    if x < rx || y < ry || x >= rx + rw || y >= ry + rh {
        return false;
    }
    let r = radius.min(rw / 2).min(rh / 2) as i64;
    let lx = (x - rx) as i64;
    let ly = (y - ry) as i64;
    let w = rw as i64;
    let h = rh as i64;
    let cx = if lx < r {
        r - lx
    } else if lx >= w - r {
        lx - (w - r - 1)
    } else {
        0
    };
    let cy = if ly < r {
        r - ly
    } else if ly >= h - r {
        ly - (h - r - 1)
    } else {
        0
    };
    cx * cx + cy * cy <= r * r
}

fn fill_rounded_rect(
    img: &mut RgbaImage,
    rx: u32,
    ry: u32,
    rw: u32,
    rh: u32,
    radius: u32,
    color: Rgba<u8>,
) {
    let x_end = (rx + rw).min(img.width());
    let y_end = (ry + rh).min(img.height());
    for y in ry..y_end {
        for x in rx..x_end {
            if inside_rounded_rect(x, y, rx, ry, rw, rh, radius) {
                blend_pixel(img.get_pixel_mut(x, y), color);
            }
        }
    }
}

fn stroke_rounded_rect(
    img: &mut RgbaImage,
    rx: u32,
    ry: u32,
    rw: u32,
    rh: u32,
    radius: u32,
    color: Rgba<u8>,
) {
    let x_end = (rx + rw).min(img.width());
    let y_end = (ry + rh).min(img.height());
    for y in ry..y_end {
        for x in rx..x_end {
            if inside_rounded_rect(x, y, rx, ry, rw, rh, radius)
                && !inside_rounded_rect(
                    x,
                    y,
                    rx + 1,
                    ry + 1,
                    rw.saturating_sub(2),
                    rh.saturating_sub(2),
                    radius.saturating_sub(1),
                )
            {
                blend_pixel(img.get_pixel_mut(x, y), color);
            }
        }
    }
}

fn blit_rounded(dst: &mut RgbaImage, src: &RgbaImage, dx: u32, dy: u32, radius: u32) {
    let w = src.width();
    let h = src.height();
    for y in 0..h {
        for x in 0..w {
            let tx = dx + x;
            let ty = dy + y;
            if tx < dst.width()
                && ty < dst.height()
                && inside_rounded_rect(tx, ty, dx, dy, w, h, radius)
            {
                blend_pixel(dst.get_pixel_mut(tx, ty), *src.get_pixel(x, y));
            }
        }
    }
}

fn truncate_ascii(text: &str, max_chars: usize) -> String {
    let clean: String = text
        .chars()
        .map(|c| if c.is_ascii() { c.to_ascii_uppercase() } else { ' ' })
        .collect();
    if clean.len() <= max_chars {
        clean
    } else {
        format!("{}...", &clean[..max_chars.saturating_sub(3)])
    }
}

fn measure_text(text: &str, scale: u32) -> u32 {
    if text.is_empty() {
        return 0;
    }
    text.chars().count() as u32 * 6 * scale - scale
}

fn draw_text(img: &mut RgbaImage, x: u32, y: u32, scale: u32, color: Rgba<u8>, text: &str) {
    let mut cx = x;
    for ch in text.chars() {
        let rows = glyph(ch.to_ascii_uppercase());
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits >> (4 - rx)) & 1 == 1 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px = cx + rx * scale + sx;
                            let py = y + ry as u32 * scale + sy;
                            if px < img.width() && py < img.height() {
                                blend_pixel(img.get_pixel_mut(px, py), color);
                            }
                        }
                    }
                }
            }
        }
        cx += 6 * scale;
    }
}

fn glyph(ch: char) -> [u8; 7] {
    match ch {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '|' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '<' => [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02],
        '%' => [0x19, 0x19, 0x02, 0x04, 0x08, 0x13, 0x13],
        '\'' => [0x04, 0x04, 0x08, 0x00, 0x00, 0x00, 0x00],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '&' => [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D],
        _ => [0x00; 7],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raesir_backend::game_sessions::{GamePlaytime, TimeBucket};

    fn sample_review() -> YearInReview {
        YearInReview {
            year: 2026,
            total_seconds: 180_000,
            session_count: 42,
            unique_games: 8,
            active_days: 35,
            longest_streak_days: 9,
            longest_session: None,
            top_game: Some(GamePlaytime {
                game_key: "steam:1".into(),
                title: "Elden Ring".into(),
                total_seconds: 90_000,
                session_count: 18,
                share: 0.5,
                last_played: 1_700_000_000,
                beaten: true,
            }),
            top_games: vec![
                GamePlaytime {
                    game_key: "steam:1".into(),
                    title: "Elden Ring".into(),
                    total_seconds: 90_000,
                    session_count: 18,
                    share: 0.5,
                    last_played: 1_700_000_000,
                    beaten: true,
                },
                GamePlaytime {
                    game_key: "steam:2".into(),
                    title: "Hades II".into(),
                    total_seconds: 54_000,
                    session_count: 12,
                    share: 0.3,
                    last_played: 1_700_000_000,
                    beaten: false,
                },
            ],
            monthly_buckets: vec![TimeBucket {
                label: "Jan".into(),
                detail_label: "January 2026".into(),
                seconds: 180_000,
                sessions: 42,
                is_current: false,
            }],
            peak_month: Some(("January".into(), 180_000)),
            peak_weekday: Some(("Saturday".into(), 72_000)),
            time_of_day_label: "Night owl".into(),
            beaten_count: 4,
            goal_target: Some(12),
            milestones: Vec::new(),
        }
    }

    #[test]
    fn share_card_renders_valid_png_with_and_without_cover() {
        let review = sample_review();
        let dir = tempfile::tempdir().unwrap();

        let no_cover = dir.path().join("no-cover.png");
        save_share_card(&no_cover, &review, None).unwrap();
        let decoded = image_codec::open(&no_cover).unwrap();
        assert_eq!(decoded.width(), CARD_WIDTH);
        assert_eq!(decoded.height(), CARD_HEIGHT);

        let cover = RgbaImage::from_fn(200, 300, |x, y| {
            Rgba([(x % 255) as u8, (y % 255) as u8, 180, 255])
        });
        let with_cover = dir.path().join("with-cover.png");
        save_share_card(&with_cover, &review, Some(&cover)).unwrap();
        let decoded_cover = image_codec::open(&with_cover).unwrap();
        assert_eq!(decoded_cover.width(), CARD_WIDTH);
        assert_eq!(decoded_cover.height(), CARD_HEIGHT);
        assert_ne!(decoded.into_rgba8().into_raw(), decoded_cover.into_rgba8().into_raw());
    }

    #[test]
    fn share_card_handles_empty_year_without_panicking() {
        let empty = YearInReview {
            year: 2026,
            total_seconds: 0,
            session_count: 0,
            unique_games: 0,
            active_days: 0,
            longest_streak_days: 0,
            longest_session: None,
            top_game: None,
            top_games: Vec::new(),
            monthly_buckets: Vec::new(),
            peak_month: None,
            peak_weekday: None,
            time_of_day_label: "Evening player".into(),
            beaten_count: 0,
            goal_target: None,
            milestones: Vec::new(),
        };
        let rendered = render_share_card(&empty, None);
        assert_eq!(rendered.dimensions(), (CARD_WIDTH, CARD_HEIGHT));
    }
}
