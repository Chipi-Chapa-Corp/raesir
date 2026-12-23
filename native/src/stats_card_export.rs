use gpui::RenderImage;
use image_codec::{DynamicImage, ImageFormat, Rgba, RgbaImage, imageops};
use raesir_backend::game_sessions::{YearInReview, format_duration, format_hours};
use resvg::{tiny_skia, usvg};
use std::{
    f32::consts::TAU,
    fmt::Write as _,
    path::Path,
    sync::{Arc, OnceLock},
};

pub(crate) const CARD_WIDTH: u32 = 1600;
pub(crate) const CARD_HEIGHT: u32 = 900;

const FONT_STACK: &str = "'Adwaita Sans', 'Inter', 'Cantarell', 'Segoe UI', 'Noto Sans', sans-serif";
const RAESIR_ICON_PATH: &str = "M66 20C98 20 116 29 124 46C126 50 130 50 132 46C140 29 158 20 190 20C234 20 256 44 256 96C256 125 244 139 218 139H154C149 139 147 142 147 147C147 177 162 190 192 190C208 190 217 186 227 178A19.21 19.21 0 0 1 251 208C236 220 216 228 190 228C159 228 140 219 131 202C129 198 125 198 123 202C114 219 95 228 62 228C19 228 0 206 0 165C0 123 22 102 72 102H101C106 102 108 99 108 94C108 69 94 58 66 58C51 58 42 63 32 71A19.21 19.21 0 0 1 8 41C23 29 41 20 66 20ZM100 138H72C49 138 39 146 39 164C39 182 49 191 69 191C93 191 108 178 108 152V146C108 141 105 138 100 138ZM154 103H210C216 103 218 99 218 93C217 69 206 57 187 57C167 57 153 69 149 93C148 99 150 103 154 103Z";
const STEAM_ICON_PATH: &str = "M11.979 0C5.678 0 .511 4.86.022 11.037l6.432 2.658c.545-.371 1.203-.59 1.912-.59.063 0 .125.004.188.006l2.861-4.142V8.91c0-2.495 2.028-4.524 4.524-4.524 2.494 0 4.524 2.031 4.524 4.527s-2.03 4.525-4.524 4.525h-.105l-4.076 2.911c0 .052.004.105.004.159 0 1.875-1.515 3.396-3.39 3.396-1.635 0-3.016-1.173-3.331-2.727L.436 15.27C1.862 20.307 6.486 24 11.979 24c6.627 0 11.999-5.373 11.999-12S18.605 0 11.979 0zM7.54 18.21l-1.473-.61c.262.543.714.999 1.314 1.25 1.297.539 2.793-.076 3.332-1.375.263-.63.264-1.319.005-1.949s-.75-1.121-1.377-1.383c-.624-.26-1.29-.249-1.878-.03l1.523.63c.956.4 1.409 1.5 1.009 2.455-.397.957-1.497 1.41-2.454 1.012H7.54zm11.415-9.303c0-1.662-1.353-3.015-3.015-3.015-1.665 0-3.015 1.353-3.015 3.015 0 1.665 1.35 3.015 3.015 3.015 1.663 0 3.015-1.35 3.015-3.015zm-5.273-.005c0-1.252 1.013-2.266 2.265-2.266 1.249 0 2.266 1.014 2.266 2.266 0 1.251-1.017 2.265-2.266 2.265-1.253 0-2.265-1.014-2.265-2.265z";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CardTheme {
    Raesir,
    Steam,
}

impl CardTheme {
    fn accent_hex(self) -> &'static str {
        match self {
            Self::Raesir => "#d88876",
            Self::Steam => "#66c0f4",
        }
    }

    fn accent_hi_hex(self) -> &'static str {
        match self {
            Self::Raesir => "#eaa68a",
            Self::Steam => "#8cd2fb",
        }
    }

    fn accent_rgb(self) -> [f32; 3] {
        match self {
            Self::Raesir => [216., 136., 118.],
            Self::Steam => [102., 192., 244.],
        }
    }

    fn ink_rgb(self) -> [f32; 3] {
        match self {
            Self::Raesir => [10., 12., 13.],
            Self::Steam => [8., 13., 20.],
        }
    }

    fn palette(self) -> [&'static str; 5] {
        match self {
            Self::Raesir => ["#d88876", "#66c0f4", "#89d6b3", "#e8c47a", "#a89cf0"],
            Self::Steam => ["#66c0f4", "#d88876", "#89d6b3", "#e8c47a", "#a89cf0"],
        }
    }

    fn brand_title(self) -> &'static str {
        match self {
            Self::Raesir => "Year in review",
            Self::Steam => "Steam Replay",
        }
    }

    fn footer_signature(self, year: i32) -> String {
        match self {
            Self::Raesir => format!("Raesir  ·  {year}"),
            Self::Steam => format!("Steam Replay {year}  ·  Raesir"),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CardDonutSlice {
    pub label: String,
    pub share_pct: f32,
}

pub(crate) struct ShareCardInput<'a> {
    pub review: &'a YearInReview,
    pub theme: CardTheme,
    pub covers: &'a [RgbaImage],
    pub donut_slices: &'a [CardDonutSlice],
}

pub(crate) fn extract_rgba(image: &RenderImage) -> Option<RgbaImage> {
    let size = image.size(0);
    let mut bytes = image.as_bytes(0)?.to_vec();
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, bytes)
}

fn font_database() -> Arc<usvg::fontdb::Database> {
    static DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    })
    .clone()
}

pub(crate) fn render_styled_share_card(input: &ShareCardInput<'_>) -> RgbaImage {
    let mut canvas = build_background(input.covers.first(), input.theme);

    let backdrop_svg = build_backdrop_svg(input.review.year, input.theme);
    composite_svg(&mut canvas, &backdrop_svg);

    draw_poster_fan(&mut canvas, input.covers);

    let foreground_svg = build_foreground_svg(input);
    composite_svg(&mut canvas, &foreground_svg);

    canvas
}

pub(crate) fn save_styled_share_card(
    path: &Path,
    input: &ShareCardInput<'_>,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let image = render_styled_share_card(input);
    image
        .save_with_format(path, ImageFormat::Png)
        .map_err(|e| format!("Could not save share card: {e}"))
}

#[cfg(test)]
pub(crate) fn render_share_card(review: &YearInReview, cover: Option<&RgbaImage>) -> RgbaImage {
    let covers: Vec<RgbaImage> = cover.cloned().into_iter().collect();
    let slices: Vec<CardDonutSlice> = review
        .store_breakdown
        .iter()
        .map(|s| CardDonutSlice {
            label: s.name.clone(),
            share_pct: s.share_pct,
        })
        .collect();
    render_styled_share_card(&ShareCardInput {
        review,
        theme: CardTheme::Raesir,
        covers: &covers,
        donut_slices: &slices,
    })
}

#[cfg(test)]
pub(crate) fn save_share_card(
    path: &Path,
    review: &YearInReview,
    cover: Option<&RgbaImage>,
) -> Result<(), String> {
    let covers: Vec<RgbaImage> = cover.cloned().into_iter().collect();
    let slices: Vec<CardDonutSlice> = review
        .store_breakdown
        .iter()
        .map(|s| CardDonutSlice {
            label: s.name.clone(),
            share_pct: s.share_pct,
        })
        .collect();
    save_styled_share_card(
        path,
        &ShareCardInput {
            review,
            theme: CardTheme::Raesir,
            covers: &covers,
            donut_slices: &slices,
        },
    )
}

fn build_background(cover: Option<&RgbaImage>, theme: CardTheme) -> RgbaImage {
    let ink = theme.ink_rgb();
    let accent = theme.accent_rgb();
    let mut bg = if let Some(cover) = cover {
        let small = DynamicImage::ImageRgba8(cover.clone())
            .resize_to_fill(160, 90, imageops::FilterType::Triangle)
            .into_rgba8();
        let blurred = imageops::fast_blur(&small, 11.);
        DynamicImage::ImageRgba8(blurred)
            .resize_exact(CARD_WIDTH, CARD_HEIGHT, imageops::FilterType::CatmullRom)
            .into_rgba8()
    } else {
        RgbaImage::from_fn(CARD_WIDTH, CARD_HEIGHT, |x, y| {
            let fx = x as f32 / CARD_WIDTH as f32;
            let fy = y as f32 / CARD_HEIGHT as f32;
            let glow = ((1. - ((fx - 0.78).powi(2) + (fy - 0.32).powi(2)).sqrt() * 1.15).max(0.))
                .powi(2);
            let r = (ink[0] + accent[0] * 0.22 * glow).clamp(0., 255.) as u8;
            let g = (ink[1] + accent[1] * 0.22 * glow).clamp(0., 255.) as u8;
            let b = (ink[2] + accent[2] * 0.22 * glow).clamp(0., 255.) as u8;
            Rgba([r, g, b, 255])
        })
    };

    for y in 0..CARD_HEIGHT {
        let fy = y as f32 / CARD_HEIGHT as f32;
        for x in 0..CARD_WIDTH {
            let fx = x as f32 / CARD_WIDTH as f32;
            let left_weight = (1. - ((fx - 0.12) / 0.85).clamp(0., 1.)).powf(1.35);
            let bottom_weight = ((fy - 0.38) / 0.62).clamp(0., 1.).powf(1.4);
            let scrim = (0.50 + 0.38 * left_weight + 0.34 * bottom_weight).clamp(0.46, 0.93);

            let dx = (fx - 0.74) * 1.35;
            let dy = fy - 0.38;
            let halo = (1. - (dx * dx + dy * dy).sqrt() * 1.45).max(0.).powi(2) * 0.14;

            let hash = x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263);
            let hash = (hash ^ (hash >> 13)).wrapping_mul(1_274_126_177);
            let grain = (((hash >> 24) & 7) as f32 - 3.5) * 0.75;

            let p = bg.get_pixel_mut(x, y);
            for c in 0..3 {
                let base = p.0[c] as f32 * (1. - scrim) + ink[c] * scrim;
                let lit = base * (1. - halo) + accent[c] * halo + grain;
                p.0[c] = lit.clamp(0., 255.) as u8;
            }
            p.0[3] = 255;
        }
    }
    bg
}

fn build_backdrop_svg(year: i32, theme: CardTheme) -> String {
    let accent = theme.accent_hex();
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{CARD_WIDTH}" height="{CARD_HEIGHT}" viewBox="0 0 {CARD_WIDTH} {CARD_HEIGHT}">
  <defs>
    <radialGradient id="spot" cx="76%" cy="36%" r="44%">
      <stop offset="0%" stop-color="{accent}" stop-opacity="0.22"/>
      <stop offset="62%" stop-color="{accent}" stop-opacity="0.05"/>
      <stop offset="100%" stop-color="{accent}" stop-opacity="0"/>
    </radialGradient>
  </defs>
  <rect width="{CARD_WIDTH}" height="{CARD_HEIGHT}" fill="url(#spot)"/>
  <text x="1556" y="236" text-anchor="end" font-family="{FONT_STACK}" font-size="252" font-weight="800" letter-spacing="-10" fill="#ffffff" fill-opacity="0.055">{year}</text>
</svg>"##
    )
}

fn draw_poster_fan(canvas: &mut RgbaImage, covers: &[RgbaImage]) {
    if covers.is_empty() {
        return;
    }
    let slots: [(usize, u32, u32, u32, u32, u32, f32, u32); 3] = [
        (2, 1326, 248, 210, 315, 18, 0.74, 24),
        (1, 1146, 194, 256, 384, 20, 0.90, 34),
        (0, 944, 134, 318, 477, 24, 1.00, 48),
    ];
    for (idx, x, y, w, h, radius, opacity, shadow_blur) in slots {
        let Some(cover) = covers.get(idx) else {
            continue;
        };
        draw_soft_shadow(canvas, x, y + 18, w, h, radius, shadow_blur, opacity * 0.58);
        let resized = DynamicImage::ImageRgba8(cover.clone())
            .resize_to_fill(w, h, imageops::FilterType::Lanczos3)
            .into_rgba8();
        blit_rounded_alpha(canvas, &resized, x, y, radius, opacity);
        stroke_rounded_rect(
            canvas,
            x,
            y,
            w,
            h,
            radius,
            Rgba([255, 255, 255, (opacity * 46.) as u8]),
        );
    }
}

fn draw_soft_shadow(
    canvas: &mut RgbaImage,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    radius: u32,
    spread: u32,
    strength: f32,
) {
    let layers = 7u32;
    for step in (0..layers).rev() {
        let pad = (step + 1) * spread / layers;
        let frac = 1. - (step as f32 / layers as f32);
        let alpha = (strength * frac * frac * 54.).clamp(2., 90.) as u8;
        let sx = x.saturating_sub(pad);
        let sy = y.saturating_sub(pad / 2);
        let sw = (w + pad * 2).min(canvas.width().saturating_sub(sx));
        let sh = (h + pad * 2).min(canvas.height().saturating_sub(sy));
        fill_rounded_rect(canvas, sx, sy, sw, sh, radius + pad / 2, Rgba([0, 0, 0, alpha]));
    }
}

fn build_foreground_svg(input: &ShareCardInput<'_>) -> String {
    let review = input.review;
    let theme = input.theme;
    let accent = theme.accent_hex();
    let accent_hi = theme.accent_hi_hex();
    let palette = theme.palette();

    let mut svg = String::with_capacity(12_000);
    let _ = write!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{CARD_WIDTH}" height="{CARD_HEIGHT}" viewBox="0 0 {CARD_WIDTH} {CARD_HEIGHT}">
  <defs>
    <linearGradient id="brand-coral" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#eaa68a"/>
      <stop offset="55%" stop-color="#d77f6b"/>
      <stop offset="100%" stop-color="#b75b57"/>
    </linearGradient>
    <linearGradient id="brand-steam" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#8cd2fb"/>
      <stop offset="100%" stop-color="#4093cc"/>
    </linearGradient>
  </defs>
"##
    );

    match theme {
        CardTheme::Raesir => {
            let _ = write!(
                svg,
                r##"  <g transform="translate(76 52)">
    <rect width="38" height="38" rx="10" fill="url(#brand-coral)"/>
    <g transform="translate(5.5 5.8) scale(0.105)">
      <path fill="#fff7f0" fill-rule="evenodd" d="{RAESIR_ICON_PATH}"/>
    </g>
  </g>
"##
            );
        }
        CardTheme::Steam => {
            let _ = write!(
                svg,
                r##"  <g transform="translate(76 52) scale(1.583)">
    <path fill="url(#brand-steam)" d="{STEAM_ICON_PATH}"/>
  </g>
"##
            );
        }
    }

    let _ = write!(
        svg,
        r##"  <text x="128" y="79" font-family="{FONT_STACK}" font-size="23" font-weight="700" fill="#eef4f2">{brand}</text>
  <text x="{year_x}" y="79" font-family="{FONT_STACK}" font-size="23" font-weight="700" fill="{accent_hi}">{year}</text>
"##,
        brand = escape_xml(theme.brand_title()),
        year_x = match theme {
            CardTheme::Raesir => 298,
            CardTheme::Steam => 286,
        },
        year = review.year,
    );

    let hero = format_hours(review.total_seconds);
    let _ = write!(
        svg,
        r##"  <text x="74" y="232" font-family="{FONT_STACK}" font-size="136" font-weight="800" letter-spacing="-4.5" fill="#f5f8f6">{hero}</text>
"##,
        hero = escape_xml(&hero),
    );

    let mut kpis: Vec<(String, &str, &str)> = Vec::new();
    if review.session_count > 0 {
        kpis.push((review.session_count.to_string(), "Sessions", "#f3f7f5"));
    }
    if review.unique_games > 0 {
        kpis.push((review.unique_games.to_string(), "Games", "#f3f7f5"));
    }
    if review.longest_streak_days > 0 {
        kpis.push((
            format!("{}d", review.longest_streak_days),
            "Streak",
            if review.achievements_unlocked == 0 {
                accent_hi
            } else {
                "#f3f7f5"
            },
        ));
    }
    if review.achievements_unlocked > 0 {
        kpis.push((
            review.achievements_unlocked.to_string(),
            "Achievements",
            accent_hi,
        ));
    } else if review.active_days > 0 && kpis.len() < 4 {
        kpis.push((review.active_days.to_string(), "Active days", "#f3f7f5"));
    }
    kpis.truncate(4);

    let mut kx = 76.0f32;
    for (val, label, color) in &kpis {
        let _ = write!(
            svg,
            r##"  <text x="{kx:.1}" y="314" font-family="{FONT_STACK}" font-size="44" font-weight="800" fill="{color}">{val}</text>
  <text x="{kx:.1}" y="342" font-family="{FONT_STACK}" font-size="17" font-weight="500" fill="#9fb0b8">{label}</text>
"##,
            val = escape_xml(val),
            label = escape_xml(label),
        );
        let col_step = (val.len().max(label.len()) as f32 * 13.5).clamp(152., 210.);
        kx += col_step;
    }

    let max_month_secs = review
        .monthly_buckets
        .iter()
        .map(|b| b.seconds)
        .max()
        .unwrap_or(0);
    let has_skyline = review.monthly_buckets.len() == 12 && max_month_secs > 0;
    if has_skyline {
        let _ = write!(
            svg,
            r##"  <text x="76" y="396" font-family="{FONT_STACK}" font-size="17" font-weight="600" fill="#9fb0b8">Playtime rhythm</text>
"##
        );
        if let Some((month, secs)) = &review.peak_month {
            let peak_text = format!("Peak {month} · {}", format_duration(*secs));
            let _ = write!(
                svg,
                r##"  <text x="858" y="396" text-anchor="end" font-family="{FONT_STACK}" font-size="17" font-weight="600" fill="{accent_hi}">{peak}</text>
"##,
                peak = escape_xml(&peak_text),
            );
        }

        let bar_area_x = 76.0f32;
        let bar_area_w = 782.0f32;
        let gap = 14.0f32;
        let bar_w = (bar_area_w - gap * 11.) / 12.;
        let base_y = 516.0f32;
        let max_bar_h = 84.0f32;

        for (i, b) in review.monthly_buckets.iter().enumerate() {
            let bx = bar_area_x + i as f32 * (bar_w + gap);
            let cx = bx + bar_w * 0.5;
            let is_peak = b.seconds == max_month_secs;
            if b.seconds == 0 {
                let _ = write!(
                    svg,
                    r##"  <rect x="{bx:.1}" y="{y:.1}" width="{bar_w:.1}" height="4" rx="2" fill="#ffffff" fill-opacity="0.10"/>
"##,
                    y = base_y - 4.,
                );
            } else {
                let h = ((b.seconds as f32 / max_month_secs as f32) * max_bar_h).max(10.);
                let by = base_y - h;
                let fill_op = if is_peak { "1.0" } else { "0.36" };
                let _ = write!(
                    svg,
                    r##"  <rect x="{bx:.1}" y="{by:.1}" width="{bar_w:.1}" height="{h:.1}" rx="8" fill="{accent}" fill-opacity="{fill_op}"/>
"##
                );
                if is_peak {
                    let peak_dur = format_duration(b.seconds);
                    let _ = write!(
                        svg,
                        r##"  <text x="{cx:.1}" y="{ty:.1}" text-anchor="middle" font-family="{FONT_STACK}" font-size="14" font-weight="700" fill="{accent_hi}">{peak_dur}</text>
"##,
                        ty = by - 8.,
                        peak_dur = escape_xml(&peak_dur),
                    );
                }
            }
            let lbl_color = if is_peak { "#f4f7f5" } else { "#8d9ea8" };
            let lbl_weight = if is_peak { "700" } else { "500" };
            let _ = write!(
                svg,
                r##"  <text x="{cx:.1}" y="539" text-anchor="middle" font-family="{FONT_STACK}" font-size="14" font-weight="{lbl_weight}" fill="{lbl_color}">{lbl}</text>
"##,
                lbl = escape_xml(&b.label),
            );
        }
    }

    let has_donut = !input.donut_slices.is_empty();
    let list_top_y = if has_skyline { 588.0f32 } else { 420.0f32 };
    let list_w = if has_donut { 508.0f32 } else { 782.0f32 };

    let max_game_secs = review
        .top_games
        .first()
        .map_or(1, |g| g.total_seconds.max(1));

    if review.top_games.is_empty() {
        let _ = write!(
            svg,
            r##"  <text x="76" y="{y:.1}" font-family="{FONT_STACK}" font-size="22" font-weight="500" fill="#8ea0aa">No recorded playtime for {year} yet.</text>
"##,
            y = list_top_y + 32.,
            year = review.year,
        );
    } else {
        for (idx, game) in review.top_games.iter().take(5).enumerate() {
            let ry = list_top_y + idx as f32 * 51.;
            let bar_color = if idx == 0 {
                palette[0]
            } else if idx == 1 {
                palette[1]
            } else {
                "#a8bac4"
            };
            let rank_color = if idx == 0 {
                accent_hi
            } else if idx == 1 {
                palette[1]
            } else {
                "#8ea0aa"
            };
            let title = truncate_chars(&game.title, if has_donut { 26 } else { 44 });
            let dur = format_duration(game.total_seconds);
            let fill_w = ((game.total_seconds as f32 / max_game_secs as f32) * list_w)
                .clamp(12., list_w);
            let _ = write!(
                svg,
                r##"  <text x="76" y="{ry:.1}" font-family="{FONT_STACK}" font-size="18" font-weight="700" fill="{rank_color}">#{rank}</text>
  <text x="112" y="{ry:.1}" font-family="{FONT_STACK}" font-size="20" font-weight="600" fill="#f2f6f4">{title}</text>
  <text x="{end_x:.1}" y="{ry:.1}" text-anchor="end" font-family="{FONT_STACK}" font-size="18" font-weight="600" fill="#c6d3da">{dur}</text>
  <rect x="76" y="{by:.1}" width="{list_w:.1}" height="7" rx="3.5" fill="#ffffff" fill-opacity="0.10"/>
  <rect x="76" y="{by:.1}" width="{fill_w:.1}" height="7" rx="3.5" fill="{bar_color}"/>
"##,
                rank = idx + 1,
                title = escape_xml(&title),
                end_x = 76. + list_w,
                dur = escape_xml(&dur),
                by = ry + 11.,
            );
        }
    }

    if has_donut {
        let dcx = 740.0f32;
        let dcy = list_top_y + 78.;
        let r_out = 72.0f32;
        let r_in = 51.0f32;
        let total_pct: f32 = input
            .donut_slices
            .iter()
            .map(|s| s.share_pct.max(0.))
            .sum::<f32>()
            .max(1.);
        let _ = write!(
            svg,
            r##"  <circle cx="{dcx:.1}" cy="{dcy:.1}" r="{rmid:.1}" fill="none" stroke="#ffffff" stroke-opacity="0.10" stroke-width="{sw:.1}"/>
"##,
            rmid = (r_out + r_in) * 0.5,
            sw = r_out - r_in,
        );

        let gap = if input.donut_slices.len() > 1 { 0.06 } else { 0. };
        let mut angle = -TAU * 0.25;
        for (i, slice) in input.donut_slices.iter().take(4).enumerate() {
            let frac = (slice.share_pct.max(0.) / total_pct).clamp(0., 1.);
            let sweep = (frac * TAU - gap).max(0.);
            if sweep > 0.02 {
                let color = palette[i % palette.len()];
                if sweep >= TAU - 0.02 {
                    let _ = write!(
                        svg,
                        r##"  <circle cx="{dcx:.1}" cy="{dcy:.1}" r="{rmid:.1}" fill="none" stroke="{color}" stroke-width="{sw:.1}"/>
"##,
                        rmid = (r_out + r_in) * 0.5,
                        sw = r_out - r_in,
                    );
                } else {
                    let path = svg_arc_ring(dcx, dcy, r_in, r_out, angle, angle + sweep);
                    let _ = write!(svg, r##"  <path d="{path}" fill="{color}"/>"##);
                    svg.push('\n');
                }
            }
            angle += frac * TAU;
        }

        if let Some(top_slice) = input.donut_slices.first() {
            let pct_label = format!("{:.0}%", top_slice.share_pct.round());
            let name_label = truncate_chars(&top_slice.label, 11);
            let _ = write!(
                svg,
                r##"  <text x="{dcx:.1}" y="{py:.1}" text-anchor="middle" font-family="{FONT_STACK}" font-size="31" font-weight="800" fill="#f5f8f6">{pct_label}</text>
  <text x="{dcx:.1}" y="{ly:.1}" text-anchor="middle" font-family="{FONT_STACK}" font-size="14" font-weight="600" fill="#a2b4bd">{name_label}</text>
"##,
                py = dcy + 6.,
                ly = dcy + 27.,
                pct_label = escape_xml(&pct_label),
                name_label = escape_xml(&name_label),
            );
        }

        for (i, slice) in input.donut_slices.iter().take(3).enumerate() {
            let ly = dcy + r_out + 30. + i as f32 * 27.;
            let color = palette[i % palette.len()];
            let label = truncate_chars(&slice.label, 14);
            let pct = format!("{:.0}%", slice.share_pct.round());
            let _ = write!(
                svg,
                r##"  <circle cx="{dot_x:.1}" cy="{dot_y:.1}" r="5" fill="{color}"/>
  <text x="{tx:.1}" y="{ly:.1}" font-family="{FONT_STACK}" font-size="16" font-weight="600" fill="#e6eff2">{label}</text>
  <text x="{rx:.1}" y="{ly:.1}" text-anchor="end" font-family="{FONT_STACK}" font-size="16" font-weight="600" fill="#9eb0b9">{pct}</text>
"##,
                dot_x = dcx - 88.,
                dot_y = ly - 5.,
                tx = dcx - 75.,
                rx = dcx + 96.,
                label = escape_xml(&label),
                pct = escape_xml(&pct),
            );
        }
    }

    if let Some(top) = review.top_game.as_ref().or_else(|| review.top_games.first()) {
        let title_size = if top.title.chars().count() > 20 {
            30
        } else if top.title.chars().count() > 14 {
            36
        } else {
            42
        };
        let top_title = truncate_chars(&top.title, 28);
        let share_pct = (top.share * 100.).round() as u32;
        let sub = if share_pct > 0 {
            format!(
                "{}  ·  {}% of {}",
                format_hours(top.total_seconds),
                share_pct,
                review.year
            )
        } else {
            format_hours(top.total_seconds)
        };
        let _ = write!(
            svg,
            r##"  <text x="944" y="666" font-family="{FONT_STACK}" font-size="17" font-weight="700" fill="{accent_hi}">#1 in {year}</text>
  <text x="944" y="716" font-family="{FONT_STACK}" font-size="{title_size}" font-weight="800" letter-spacing="-1" fill="#f5f8f6">{top_title}</text>
  <text x="944" y="752" font-family="{FONT_STACK}" font-size="20" font-weight="500" fill="#b4c4cd">{sub}</text>
"##,
            year = review.year,
            top_title = escape_xml(&top_title),
            sub = escape_xml(&sub),
        );
    }

    if let Some(target) = review.goal_target {
        let pct = (review.beaten_count as f32 / target.max(1) as f32).clamp(0., 1.);
        let bar_w = 310.0f32;
        let fill_w = (pct * bar_w).clamp(0., bar_w);
        let _ = write!(
            svg,
            r##"  <text x="944" y="810" font-family="{FONT_STACK}" font-size="16" font-weight="600" fill="#a2b4bd">{year} goal</text>
  <text x="1254" y="810" text-anchor="end" font-family="{FONT_STACK}" font-size="16" font-weight="700" fill="#eef4f2">{beaten} / {target}</text>
  <rect x="944" y="822" width="{bar_w:.1}" height="8" rx="4" fill="#ffffff" fill-opacity="0.12"/>
  <rect x="944" y="822" width="{fill_w:.1}" height="8" rx="4" fill="{accent}"/>
"##,
            year = review.year,
            beaten = review.beaten_count,
        );
    }

    let _ = write!(
        svg,
        r##"  <text x="1536" y="846" text-anchor="end" font-family="{FONT_STACK}" font-size="16" font-weight="600" fill="#ffffff" fill-opacity="0.44">{sig}</text>
</svg>"##,
        sig = escape_xml(&theme.footer_signature(review.year)),
    );

    svg
}

fn svg_arc_ring(cx: f32, cy: f32, r_in: f32, r_out: f32, a0: f32, a1: f32) -> String {
    let x0_out = cx + r_out * a0.cos();
    let y0_out = cy + r_out * a0.sin();
    let x1_out = cx + r_out * a1.cos();
    let y1_out = cy + r_out * a1.sin();
    let x1_in = cx + r_in * a1.cos();
    let y1_in = cy + r_in * a1.sin();
    let x0_in = cx + r_in * a0.cos();
    let y0_in = cy + r_in * a0.sin();
    let large = if (a1 - a0).abs() > std::f32::consts::PI {
        1
    } else {
        0
    };
    format!(
        "M {x0_out:.2} {y0_out:.2} A {r_out:.2} {r_out:.2} 0 {large} 1 {x1_out:.2} {y1_out:.2} L {x1_in:.2} {y1_in:.2} A {r_in:.2} {r_in:.2} 0 {large} 0 {x0_in:.2} {y0_in:.2} Z"
    )
}

fn composite_svg(canvas: &mut RgbaImage, svg: &str) {
    let options = usvg::Options {
        fontdb: font_database(),
        ..Default::default()
    };
    let Ok(tree) = usvg::Tree::from_str(svg, &options) else {
        return;
    };
    let Some(mut pixmap) = tiny_skia::Pixmap::new(canvas.width(), canvas.height()) else {
        return;
    };
    resvg::render(&tree, tiny_skia::Transform::identity(), &mut pixmap.as_mut());
    let src = pixmap.data();
    for (idx, dst) in canvas.pixels_mut().enumerate() {
        let base = idx * 4;
        let sa = src[base + 3];
        if sa == 0 {
            continue;
        }
        let inv = 1. - (sa as f32 / 255.);
        dst.0[0] = (src[base] as f32 + dst.0[0] as f32 * inv).clamp(0., 255.) as u8;
        dst.0[1] = (src[base + 1] as f32 + dst.0[1] as f32 * inv).clamp(0., 255.) as u8;
        dst.0[2] = (src[base + 2] as f32 + dst.0[2] as f32 * inv).clamp(0., 255.) as u8;
        dst.0[3] = 255;
    }
}

fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn blend_pixel(dst: &mut Rgba<u8>, src: Rgba<u8>) {
    let sa = src.0[3] as f32 / 255.;
    let inv = 1. - sa;
    dst.0[0] = (src.0[0] as f32 * sa + dst.0[0] as f32 * inv).round() as u8;
    dst.0[1] = (src.0[1] as f32 * sa + dst.0[1] as f32 * inv).round() as u8;
    dst.0[2] = (src.0[2] as f32 * sa + dst.0[2] as f32 * inv).round() as u8;
    dst.0[3] = 255;
}

fn inside_rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> bool {
    let r = r.min(w * 0.5).min(h * 0.5);
    let dx = (r - x).max(0.).max(x - (w - r));
    let dy = (r - y).max(0.).max(y - (h - r));
    dx * dx + dy * dy <= r * r
}

fn fill_rounded_rect(
    canvas: &mut RgbaImage,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    radius: u32,
    color: Rgba<u8>,
) {
    let wf = w as f32;
    let hf = h as f32;
    let rf = radius as f32;
    for ly in 0..h {
        let py = y + ly;
        if py >= canvas.height() {
            break;
        }
        for lx in 0..w {
            let px = x + lx;
            if px >= canvas.width() {
                break;
            }
            if inside_rounded_rect(lx as f32 + 0.5, ly as f32 + 0.5, wf, hf, rf) {
                blend_pixel(canvas.get_pixel_mut(px, py), color);
            }
        }
    }
}

fn stroke_rounded_rect(
    canvas: &mut RgbaImage,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    radius: u32,
    color: Rgba<u8>,
) {
    let wf = w as f32;
    let hf = h as f32;
    let rf = radius as f32;
    for ly in 0..h {
        let py = y + ly;
        if py >= canvas.height() {
            break;
        }
        for lx in 0..w {
            let px = x + lx;
            if px >= canvas.width() {
                break;
            }
            let cx = lx as f32 + 0.5;
            let cy = ly as f32 + 0.5;
            if inside_rounded_rect(cx, cy, wf, hf, rf)
                && !inside_rounded_rect(cx - 1.5, cy - 1.5, wf - 3., hf - 3., (rf - 1.5).max(0.))
            {
                blend_pixel(canvas.get_pixel_mut(px, py), color);
            }
        }
    }
}

fn blit_rounded_alpha(
    canvas: &mut RgbaImage,
    src: &RgbaImage,
    x: u32,
    y: u32,
    radius: u32,
    opacity: f32,
) {
    let wf = src.width() as f32;
    let hf = src.height() as f32;
    let rf = radius as f32;
    for ly in 0..src.height() {
        let py = y + ly;
        if py >= canvas.height() {
            break;
        }
        for lx in 0..src.width() {
            let px = x + lx;
            if px >= canvas.width() {
                break;
            }
            if inside_rounded_rect(lx as f32 + 0.5, ly as f32 + 0.5, wf, hf, rf) {
                let mut sp = *src.get_pixel(lx, ly);
                sp.0[3] = (sp.0[3] as f32 * opacity).round().clamp(0., 255.) as u8;
                blend_pixel(canvas.get_pixel_mut(px, py), sp);
            }
        }
    }
}

pub(crate) struct TierlistExportItem {
    pub title: String,
    pub cover: Option<RgbaImage>,
}

pub(crate) struct TierlistExportLane {
    pub grade: String,
    pub accent_hex: &'static str,
    pub items: Vec<TierlistExportItem>,
}

pub(crate) struct TierlistExportInput {
    pub name: String,
    pub lanes: Vec<TierlistExportLane>,
}

pub(crate) fn render_tierlist_png(input: &TierlistExportInput) -> RgbaImage {
    const WIDTH: u32 = 1920;
    const PAD_X: u32 = 64;
    const HEADER_H: u32 = 132;
    const FOOTER_H: u32 = 52;
    const RAIL_W: u32 = 104;
    const POSTER_W: u32 = 148;
    const POSTER_H: u32 = 222;
    const GAP: u32 = 16;
    const RADIUS: u32 = 14;
    const LANE_PAD_Y: u32 = 24;
    const EMPTY_LANE_H: u32 = 96;

    let content_w = WIDTH - PAD_X * 2 - RAIL_W;
    let cols = ((content_w + GAP) / (POSTER_W + GAP)).max(1) as usize;

    let lanes: Vec<&TierlistExportLane> = if input.lanes.iter().any(|l| !l.items.is_empty()) {
        input.lanes.iter().filter(|l| !l.items.is_empty()).collect()
    } else {
        input.lanes.iter().collect()
    };

    let lane_heights: Vec<u32> = lanes
        .iter()
        .map(|lane| {
            if lane.items.is_empty() {
                EMPTY_LANE_H
            } else {
                let rows = lane.items.len().div_ceil(cols) as u32;
                LANE_PAD_Y * 2 + rows * POSTER_H + (rows - 1) * GAP
            }
        })
        .collect();

    let total_games: usize = lanes.iter().map(|l| l.items.len()).sum();
    let height = (HEADER_H + lane_heights.iter().sum::<u32>() + FOOTER_H).max(680);

    let hero_cover = lanes
        .iter()
        .flat_map(|l| l.items.iter())
        .find_map(|item| item.cover.as_ref());

    let ink = [10f32, 12f32, 13f32];
    let accent = [216f32, 136f32, 118f32];
    let mut canvas = if let Some(cover) = hero_cover {
        let small = DynamicImage::ImageRgba8(cover.clone())
            .resize_to_fill(160, ((160 * height) / WIDTH).max(60), imageops::FilterType::Triangle)
            .into_rgba8();
        let blurred = imageops::fast_blur(&small, 14.);
        DynamicImage::ImageRgba8(blurred)
            .resize_exact(WIDTH, height, imageops::FilterType::CatmullRom)
            .into_rgba8()
    } else {
        RgbaImage::from_pixel(WIDTH, height, Rgba([10, 12, 13, 255]))
    };

    for y in 0..height {
        let fy = y as f32 / height as f32;
        for x in 0..WIDTH {
            let fx = x as f32 / WIDTH as f32;
            let scrim = (0.76 + 0.16 * fy).clamp(0.74, 0.94);
            let dx = (fx - 0.16) * 1.4;
            let dy = (fy - 0.08) * 1.4;
            let halo = (1. - (dx * dx + dy * dy).sqrt() * 1.6).max(0.).powi(2) * 0.09;
            let hash = x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263);
            let hash = (hash ^ (hash >> 13)).wrapping_mul(1_274_126_177);
            let grain = (((hash >> 24) & 7) as f32 - 3.5) * 0.65;

            let p = canvas.get_pixel_mut(x, y);
            for c in 0..3 {
                let base = p.0[c] as f32 * (1. - scrim) + ink[c] * scrim;
                let lit = base * (1. - halo) + accent[c] * halo + grain;
                p.0[c] = lit.clamp(0., 255.) as u8;
            }
            p.0[3] = 255;
        }
    }

    let mut svg = String::with_capacity(8192);
    let _ = write!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{height}" viewBox="0 0 {WIDTH} {height}">
  <defs>
    <linearGradient id="brand-coral" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#eaa68a"/>
      <stop offset="55%" stop-color="#d77f6b"/>
      <stop offset="100%" stop-color="#b75b57"/>
    </linearGradient>
  </defs>
  <text x="{PAD_X}" y="78" font-family="{FONT_STACK}" font-size="44" font-weight="800" fill="#f3f5f7">{title}</text>
  <text x="{PAD_X}" y="110" font-family="{FONT_STACK}" font-size="22" font-weight="500" fill="#9ca6ad">{count_label}</text>
  <g transform="translate({brand_x}, 48) scale(0.145)">
    <path d="{RAESIR_ICON_PATH}" fill="url(#brand-coral)"/>
  </g>
  <text x="{brand_text_x}" y="76" text-anchor="end" font-family="{FONT_STACK}" font-size="24" font-weight="700" fill="#e6eaed">Raesir</text>
  <line x1="{PAD_X}" y1="{HEADER_H}" x2="{line_end}" y2="{HEADER_H}" stroke="#ffffff" stroke-opacity="0.10" stroke-width="1.5"/>
"##,
        title = escape_xml(&truncate_chars(&input.name, 48)),
        count_label = if total_games == 1 {
            "1 game".to_owned()
        } else {
            format!("{total_games} games")
        },
        brand_x = WIDTH - PAD_X - 122,
        brand_text_x = WIDTH - PAD_X,
        line_end = WIDTH - PAD_X,
    );

    let mut fallback_labels: Vec<(u32, u32, String)> = Vec::new();
    let mut y_cursor = HEADER_H;
    for (lane_idx, lane) in lanes.iter().enumerate() {
        let lh = lane_heights[lane_idx];
        let bar_h = if lane.items.is_empty() { 44 } else { 68 };
        let bar_y = y_cursor + (lh - bar_h) / 2;
        let letter_y = y_cursor + lh / 2 + 16;
        let _ = write!(
            svg,
            r##"  <rect x="{PAD_X}" y="{bar_y}" width="5" height="{bar_h}" rx="2.5" fill="{accent}"/>
  <text x="{lx}" y="{letter_y}" font-family="{FONT_STACK}" font-size="46" font-weight="800" fill="#f2f4f7">{grade}</text>
"##,
            accent = lane.accent_hex,
            lx = PAD_X + 26,
            grade = escape_xml(&lane.grade),
        );

        let grid_x = PAD_X + RAIL_W;
        let grid_y = y_cursor + LANE_PAD_Y;
        for (i, item) in lane.items.iter().enumerate() {
            let col = (i % cols) as u32;
            let row = (i / cols) as u32;
            let px = grid_x + col * (POSTER_W + GAP);
            let py = grid_y + row * (POSTER_H + GAP);
            draw_soft_shadow(&mut canvas, px, py + 8, POSTER_W, POSTER_H, RADIUS, 18, 0.55);
            if let Some(cover) = &item.cover {
                let resized = DynamicImage::ImageRgba8(cover.clone())
                    .resize_to_fill(POSTER_W, POSTER_H, imageops::FilterType::Lanczos3)
                    .into_rgba8();
                blit_rounded_alpha(&mut canvas, &resized, px, py, RADIUS, 1.0);
                stroke_rounded_rect(
                    &mut canvas,
                    px,
                    py,
                    POSTER_W,
                    POSTER_H,
                    RADIUS,
                    Rgba([255, 255, 255, 34]),
                );
            } else {
                fill_rounded_rect(
                    &mut canvas,
                    px,
                    py,
                    POSTER_W,
                    POSTER_H,
                    RADIUS,
                    Rgba([26, 29, 32, 245]),
                );
                stroke_rounded_rect(
                    &mut canvas,
                    px,
                    py,
                    POSTER_W,
                    POSTER_H,
                    RADIUS,
                    Rgba([255, 255, 255, 28]),
                );
                fallback_labels.push((px + POSTER_W / 2, py + POSTER_H / 2 + 6, item.title.clone()));
            }
        }

        y_cursor += lh;
        if lane_idx + 1 < lanes.len() {
            let _ = write!(
                svg,
                r##"  <line x1="{PAD_X}" y1="{y_cursor}" x2="{line_end}" y2="{y_cursor}" stroke="#ffffff" stroke-opacity="0.08" stroke-width="1"/>
"##,
                line_end = WIDTH - PAD_X,
            );
        }
    }

    for (cx, cy, title) in fallback_labels {
        let _ = write!(
            svg,
            r##"  <text x="{cx}" y="{cy}" text-anchor="middle" font-family="{FONT_STACK}" font-size="16" font-weight="600" fill="#d0d6dc">{label}</text>
"##,
            label = escape_xml(&truncate_chars(&title, 18)),
        );
    }

    svg.push_str("</svg>");
    composite_svg(&mut canvas, &svg);
    canvas
}

pub(crate) fn save_tierlist_png(path: &Path, input: &TierlistExportInput) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let image = render_tierlist_png(input);
    image
        .save_with_format(path, ImageFormat::Png)
        .map_err(|e| format!("Could not save tierlist PNG: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use raesir_backend::game_sessions::{GamePlaytime, StoreShare, TimeBucket};

    fn sample_review() -> YearInReview {
        let months = [
            ("Jan", "January", 80_000),
            ("Feb", "February", 110_000),
            ("Mar", "March", 210_000),
            ("Apr", "April", 195_000),
            ("May", "May", 328_320),
            ("Jun", "June", 130_000),
            ("Jul", "July", 98_000),
            ("Aug", "August", 108_000),
            ("Sep", "September", 115_000),
            ("Oct", "October", 243_360),
            ("Nov", "November", 68_000),
            ("Dec", "December", 14_300),
        ];
        YearInReview {
            year: 2026,
            total_seconds: 1_738_080,
            session_count: 857,
            unique_games: 34,
            active_days: 120,
            longest_streak_days: 15,
            longest_session: None,
            top_game: Some(GamePlaytime {
                game_key: "steam:3241660".into(),
                title: "R.E.P.O.".into(),
                total_seconds: 504_000,
                session_count: 96,
                share: 0.29,
                last_played: 1_790_000_000,
                beaten: false,
            }),
            top_games: vec![
                GamePlaytime {
                    game_key: "steam:3241660".into(),
                    title: "R.E.P.O.".into(),
                    total_seconds: 504_000,
                    session_count: 96,
                    share: 0.29,
                    last_played: 1_790_000_000,
                    beaten: false,
                },
                GamePlaytime {
                    game_key: "steam:2410490".into(),
                    title: "Sneak Out".into(),
                    total_seconds: 244_440,
                    session_count: 64,
                    share: 0.14,
                    last_played: 1_790_000_000,
                    beaten: false,
                },
                GamePlaytime {
                    game_key: "steam:1329500".into(),
                    title: "SpiderHeck".into(),
                    total_seconds: 191_520,
                    session_count: 42,
                    share: 0.11,
                    last_played: 1_790_000_000,
                    beaten: false,
                },
                GamePlaytime {
                    game_key: "steam:881100".into(),
                    title: "Noita".into(),
                    total_seconds: 134_280,
                    session_count: 30,
                    share: 0.08,
                    last_played: 1_790_000_000,
                    beaten: false,
                },
                GamePlaytime {
                    game_key: "steam:730".into(),
                    title: "Counter-Strike 2".into(),
                    total_seconds: 66_600,
                    session_count: 20,
                    share: 0.04,
                    last_played: 1_790_000_000,
                    beaten: false,
                },
            ],
            monthly_buckets: months
                .into_iter()
                .map(|(s, f, secs)| TimeBucket {
                    label: s.into(),
                    detail_label: f.into(),
                    seconds: secs,
                    sessions: 20,
                    is_current: false,
                })
                .collect(),
            peak_month: Some(("May".into(), 328_320)),
            peak_weekday: None,
            time_of_day_label: "Playtime rhythm".into(),
            beaten_count: 4,
            goal_target: Some(12),
            milestones: Vec::new(),
            store_breakdown: vec![
                StoreShare {
                    name: "Steam".into(),
                    seconds: 1_500_000,
                    games: 30,
                    share_pct: 86.3,
                },
                StoreShare {
                    name: "Epic Games".into(),
                    seconds: 238_080,
                    games: 4,
                    share_pct: 13.7,
                },
            ],
            top_genres: Vec::new(),
            achievements_unlocked: 171,
            rare_achievements: 17,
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
        assert_ne!(
            decoded.into_rgba8().into_raw(),
            decoded_cover.into_rgba8().into_raw()
        );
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
            store_breakdown: Vec::new(),
            top_genres: Vec::new(),
            achievements_unlocked: 0,
            rare_achievements: 0,
        };
        let rendered = render_share_card(&empty, None);
        assert_eq!(rendered.dimensions(), (CARD_WIDTH, CARD_HEIGHT));

        let steam_card = render_styled_share_card(&ShareCardInput {
            review: &empty,
            theme: CardTheme::Steam,
            covers: &[],
            donut_slices: &[],
        });
        assert_eq!(steam_card.dimensions(), (CARD_WIDTH, CARD_HEIGHT));
    }

    #[test]
    fn tierlist_export_renders_valid_png_with_and_without_covers() {
        let cover = RgbaImage::from_fn(200, 300, |x, y| {
            Rgba([(x % 255) as u8, (y % 255) as u8, 140, 255])
        });
        let input = TierlistExportInput {
            name: "Main".into(),
            lanes: vec![
                TierlistExportLane {
                    grade: "S".into(),
                    accent_hex: "#f87171",
                    items: vec![
                        TierlistExportItem {
                            title: "Noita".into(),
                            cover: Some(cover),
                        },
                        TierlistExportItem {
                            title: "Spacewar".into(),
                            cover: None,
                        },
                    ],
                },
                TierlistExportLane {
                    grade: "A".into(),
                    accent_hex: "#fb923c",
                    items: vec![],
                },
            ],
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tierlist.png");
        save_tierlist_png(&path, &input).unwrap();
        let decoded = image_codec::open(&path).unwrap();
        assert_eq!(decoded.width(), 1920);
        assert!(decoded.height() >= 680);
    }
}
