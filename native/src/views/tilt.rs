use gpui::{Context, ImageId, Point, RenderImage, Window, point};
use std::{sync::Arc, time::Instant};

const MAX_TILT_RAD: f32 = 8.5 * std::f32::consts::PI / 180.;
const HOVER_SCALE: f32 = 0.032;
const MAGNETIC_PULL_PX: f32 = 2.5;
const CAMERA_DISTANCE_RATIO: f32 = 3.0;
const PAD_RATIO: f32 = 0.10;
const SETTLE_EPSILON: f32 = 0.002;
const SMOOTH_SPEED: f32 = 18.;
const COLOR_DURATION_SECS: f32 = 0.05;

#[derive(Clone, Copy, Debug)]
pub(crate) struct TiltSample {
    pub x: f32,
    pub y: f32,
    pub hover: f32,
    pub color: f32,
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn move_toward(current: f32, target: f32, max_delta: f32) -> f32 {
    if (target - current).abs() <= max_delta {
        target
    } else if target > current {
        current + max_delta
    } else {
        current - max_delta
    }
}

impl TiltSample {
    fn quantized(self) -> (i16, i16, i16) {
        (
            (self.x * 200.).round() as i16,
            (self.y * 200.).round() as i16,
            (self.hover * 200.).round() as i16,
        )
    }

    pub fn scale(self) -> f32 {
        1. + HOVER_SCALE * self.hover
    }

    pub fn pull(self) -> (f32, f32) {
        (
            self.x * MAGNETIC_PULL_PX * self.hover,
            self.y * MAGNETIC_PULL_PX * self.hover,
        )
    }
}

pub(crate) struct WarpedCard {
    pub image: Arc<RenderImage>,
    pub pad_x: f32,
    pub pad_y: f32,
    pub top_left: Point<f32>,
    pub bottom_left: Point<f32>,
    pub bottom_right: Point<f32>,
    pub center: Point<f32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CachedSource {
    None,
    Image {
        id: ImageId,
        art_height: u32,
        bg_rgb: Option<u32>,
    },
    Solid(u32),
}

struct Entry {
    id: u64,
    target_x: f32,
    target_y: f32,
    target_hover: f32,
    target_color: f32,
    cur_x: f32,
    cur_y: f32,
    cur_hover: f32,
    cur_color: f32,
    source: CachedSource,
    cached_key: (i16, i16, i16, u8, u32, u32),
    warped: Option<Arc<RenderImage>>,
    top_left: Point<f32>,
    bottom_left: Point<f32>,
    bottom_right: Point<f32>,
    center: Point<f32>,
}

#[derive(Default)]
pub(crate) struct CardTilt {
    entries: Vec<Entry>,
    retired: Vec<Arc<RenderImage>>,
    last_tick: Option<Instant>,
    frame_scheduled: bool,
}

impl CardTilt {
    pub fn hover_at<V: 'static>(
        &mut self,
        id: u64,
        nx: f32,
        ny: f32,
        window: &mut Window,
        cx: &mut Context<V>,
        get_tilt: fn(&mut V) -> &mut Self,
    ) {
        let nx = nx.clamp(-1., 1.);
        let ny = ny.clamp(-1., 1.);
        for entry in &mut self.entries {
            if entry.id != id {
                entry.target_hover = 0.;
                entry.target_color = 0.;
                entry.target_x = 0.;
                entry.target_y = 0.;
            }
        }
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.target_x = nx;
            entry.target_y = ny;
            entry.target_hover = 1.;
            entry.target_color = 1.;
        } else {
            self.entries.push(Entry {
                id,
                target_x: nx,
                target_y: ny,
                target_hover: 1.,
                target_color: 1.,
                cur_x: nx * 0.35,
                cur_y: ny * 0.35,
                cur_hover: 0.15,
                cur_color: 0.,
                source: CachedSource::None,
                cached_key: (0, 0, 0, 0, 0, 0),
                warped: None,
                top_left: point(0., 0.),
                bottom_left: point(0., 0.),
                bottom_right: point(0., 0.),
                center: point(0., 0.),
            });
        }
        self.last_tick.get_or_insert_with(Instant::now);
        self.schedule(window, cx, get_tilt);
        cx.notify();
    }

    pub fn leave<V: 'static>(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<V>,
        get_tilt: fn(&mut V) -> &mut Self,
    ) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.target_hover = 0.;
            entry.target_color = 0.;
            entry.target_x = 0.;
            entry.target_y = 0.;
            self.last_tick.get_or_insert_with(Instant::now);
            self.schedule(window, cx, get_tilt);
            cx.notify();
        }
    }

    pub fn clear(&mut self) {
        for entry in self.entries.drain(..) {
            if let Some(image) = entry.warped {
                self.retired.push(image);
            }
        }
        self.last_tick = None;
    }

    pub fn sample(&self, id: u64) -> Option<TiltSample> {
        let entry = self.entries.iter().find(|e| e.id == id)?;
        (entry.cur_hover > SETTLE_EPSILON).then_some(TiltSample {
            x: entry.cur_x,
            y: entry.cur_y,
            hover: entry.cur_hover,
            color: smoothstep(entry.cur_color),
        })
    }

    pub fn warped_cover(
        &mut self,
        id: u64,
        source: &RenderImage,
        width: f32,
        height: f32,
        corner_radius: f32,
        dimmed: bool,
    ) -> Option<WarpedCard> {
        self.warped_image(id, source, width, height, height, corner_radius, None, dimmed)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn warped_titled_cover(
        &mut self,
        id: u64,
        source: &RenderImage,
        width: f32,
        art_height: f32,
        total_height: f32,
        corner_radius: f32,
        bg_rgb: u32,
        dimmed: bool,
    ) -> Option<WarpedCard> {
        self.warped_image(
            id,
            source,
            width,
            art_height,
            total_height,
            corner_radius,
            Some(bg_rgb),
            dimmed,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn warped_image(
        &mut self,
        id: u64,
        source: &RenderImage,
        width: f32,
        art_height: f32,
        total_height: f32,
        corner_radius: f32,
        bg_rgb: Option<u32>,
        dimmed: bool,
    ) -> Option<WarpedCard> {
        let index = self.entries.iter().position(|e| e.id == id)?;
        let saturation = if dimmed {
            smoothstep(self.entries[index].cur_color)
        } else {
            1.
        };
        self.warped_with(
            index,
            CachedSource::Image {
                id: source.id,
                art_height: art_height.round().max(1.) as u32,
                bg_rgb,
            },
            TiltFill::Image {
                source,
                saturation,
                art_height,
                bg_rgb,
            },
            saturation,
            width,
            total_height,
            corner_radius,
        )
    }

    pub fn warped_surface(
        &mut self,
        id: u64,
        width: f32,
        height: f32,
        corner_radius: f32,
        bg_rgb: u32,
    ) -> Option<WarpedCard> {
        let index = self.entries.iter().position(|e| e.id == id)?;
        self.warped_with(
            index,
            CachedSource::Solid(bg_rgb),
            TiltFill::Solid(bg_rgb),
            1.,
            width,
            height,
            corner_radius,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn warped_with(
        &mut self,
        index: usize,
        source_key: CachedSource,
        fill: TiltFill<'_>,
        saturation: f32,
        width: f32,
        height: f32,
        corner_radius: f32,
    ) -> Option<WarpedCard> {
        let sample = TiltSample {
            x: self.entries[index].cur_x,
            y: self.entries[index].cur_y,
            hover: self.entries[index].cur_hover,
            color: smoothstep(self.entries[index].cur_color),
        };
        if sample.hover <= SETTLE_EPSILON {
            return None;
        }
        let pad_x = (width * PAD_RATIO).ceil();
        let pad_y = (height * PAD_RATIO).ceil();
        let out_w = (width + pad_x * 2.).round().max(1.) as u32;
        let out_h = (height + pad_y * 2.).round().max(1.) as u32;
        let (qx, qy, qh) = sample.quantized();
        let qsat = (saturation * 255.).round() as u8;
        let cache_key = (qx, qy, qh, qsat, out_w, out_h);

        let needs_rebuild = self.entries[index].warped.is_none()
            || self.entries[index].source != source_key
            || self.entries[index].cached_key != cache_key;

        if needs_rebuild {
            let (image, top_left, bottom_left, bottom_right, center) =
                render_tilted(fill, width, height, pad_x, pad_y, corner_radius, sample)?;
            if let Some(old) = self.entries[index].warped.replace(image) {
                self.retired.push(old);
            }
            self.entries[index].source = source_key;
            self.entries[index].cached_key = cache_key;
            self.entries[index].top_left = top_left;
            self.entries[index].bottom_left = bottom_left;
            self.entries[index].bottom_right = bottom_right;
            self.entries[index].center = center;
        }

        let entry = &self.entries[index];
        Some(WarpedCard {
            image: entry.warped.clone()?,
            pad_x,
            pad_y,
            top_left: entry.top_left,
            bottom_left: entry.bottom_left,
            bottom_right: entry.bottom_right,
            center: entry.center,
        })
    }

    pub fn release_textures(&mut self, window: &mut Window) {
        self.retired.retain(|image| {
            if Arc::strong_count(image) > 1 {
                return true;
            }
            let _ = window.drop_image(image.clone());
            false
        });
    }

    pub fn drop_all(&mut self, window: &mut Window) {
        self.clear();
        for image in self.retired.drain(..) {
            let _ = window.drop_image(image);
        }
    }

    fn schedule<V: 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<V>,
        get_tilt: fn(&mut V) -> &mut Self,
    ) {
        if self.frame_scheduled {
            return;
        }
        self.frame_scheduled = true;
        cx.on_next_frame(window, move |this, window, cx| {
            let tilt = get_tilt(this);
            tilt.frame_scheduled = false;
            if tilt.step(Instant::now()) {
                tilt.schedule(window, cx, get_tilt);
            }
            cx.notify();
        });
    }

    fn step(&mut self, now: Instant) -> bool {
        let dt = self
            .last_tick
            .replace(now)
            .map_or(1. / 60., |prev| now.saturating_duration_since(prev).as_secs_f32())
            .clamp(1. / 240., 0.05);
        let alpha = 1. - (-SMOOTH_SPEED * dt).exp();
        let color_step = dt / COLOR_DURATION_SECS;
        let mut active = false;
        let mut i = 0;
        while i < self.entries.len() {
            let entry = &mut self.entries[i];
            entry.cur_x += (entry.target_x - entry.cur_x) * alpha;
            entry.cur_y += (entry.target_y - entry.cur_y) * alpha;
            entry.cur_hover += (entry.target_hover - entry.cur_hover) * alpha;
            entry.cur_color = move_toward(entry.cur_color, entry.target_color, color_step);
            let settled = (entry.target_x - entry.cur_x).abs() < SETTLE_EPSILON
                && (entry.target_y - entry.cur_y).abs() < SETTLE_EPSILON
                && (entry.target_hover - entry.cur_hover).abs() < SETTLE_EPSILON
                && (entry.target_color - entry.cur_color).abs() < SETTLE_EPSILON;
            if settled {
                entry.cur_x = entry.target_x;
                entry.cur_y = entry.target_y;
                entry.cur_hover = entry.target_hover;
                entry.cur_color = entry.target_color;
                if entry.target_hover == 0. {
                    let removed = self.entries.remove(i);
                    if let Some(image) = removed.warped {
                        self.retired.push(image);
                    }
                    continue;
                }
            } else {
                active = true;
            }
            i += 1;
        }
        if !active {
            self.last_tick = None;
        }
        active
    }
}

#[derive(Clone, Copy)]
struct Mat3([[f32; 3]; 3]);

impl Mat3 {
    fn project(self, u: f32, v: f32) -> (f32, f32) {
        let m = self.0;
        let x = m[0][0] * u + m[0][1] * v + m[0][2];
        let y = m[1][0] * u + m[1][1] * v + m[1][2];
        let w = m[2][0] * u + m[2][1] * v + m[2][2];
        (x / w, y / w)
    }

    fn inverse(self) -> Option<Self> {
        let m = self.0;
        let c00 = m[1][1] * m[2][2] - m[1][2] * m[2][1];
        let c01 = -(m[1][0] * m[2][2] - m[1][2] * m[2][0]);
        let c02 = m[1][0] * m[2][1] - m[1][1] * m[2][0];
        let c10 = -(m[0][1] * m[2][2] - m[0][2] * m[2][1]);
        let c11 = m[0][0] * m[2][2] - m[0][2] * m[2][0];
        let c12 = -(m[0][0] * m[2][1] - m[0][1] * m[2][0]);
        let c20 = m[0][1] * m[1][2] - m[0][2] * m[1][1];
        let c21 = -(m[0][0] * m[1][2] - m[0][2] * m[1][0]);
        let c22 = m[0][0] * m[1][1] - m[0][1] * m[1][0];
        let det = m[0][0] * c00 + m[0][1] * c01 + m[0][2] * c02;
        if det.abs() < 1e-8 {
            return None;
        }
        let inv = 1. / det;
        Some(Self([
            [c00 * inv, c10 * inv, c20 * inv],
            [c01 * inv, c11 * inv, c21 * inv],
            [c02 * inv, c12 * inv, c22 * inv],
        ]))
    }
}

fn homography(
    width: f32,
    height: f32,
    ox: f32,
    oy: f32,
    sample: TiltSample,
) -> Mat3 {
    let hw = width * 0.5;
    let hh = height * 0.5;
    let ry = -sample.x * MAX_TILT_RAD * sample.hover;
    let rx = sample.y * MAX_TILT_RAD * sample.hover;
    let (sy, cy) = ry.sin_cos();
    let (sx, cx) = rx.sin_cos();
    let d = width.max(height) * CAMERA_DISTANCE_RATIO;
    let sd = sample.scale() * d;
    let (pull_x, pull_y) = sample.pull();
    let tx = ox + pull_x;
    let ty = oy + pull_y;
    let w0 = hw * sy * cx;
    let w1 = -hh * sx;
    Mat3([
        [sd * hw * cy + tx * w0, tx * w1, tx * d],
        [sd * hw * sy * sx + ty * w0, sd * hh * cx + ty * w1, ty * d],
        [w0, w1, d],
    ])
}

enum TiltFill<'a> {
    Image {
        source: &'a RenderImage,
        saturation: f32,
        art_height: f32,
        bg_rgb: Option<u32>,
    },
    Solid(u32),
}

fn rgb_to_bgr(rgb: u32) -> (f32, f32, f32) {
    (
        (rgb & 0xff) as f32,
        ((rgb >> 8) & 0xff) as f32,
        ((rgb >> 16) & 0xff) as f32,
    )
}

#[inline(always)]
fn fast_neg_exp(x: f32) -> f32 {
    if x <= -10.0 {
        return 0.0;
    }
    let t = x * std::f32::consts::LOG2_E;
    let ki = t as i32 - i32::from(t < (t as i32) as f32);
    let f = t - ki as f32;
    let p = 1.0
        + f * (0.693_147_2
            + f * (0.240_226_5 + f * (0.055_504_1 + f * (0.009_618_1 + f * 0.001_504_1))));
    let bits = ((ki + 127) as u32) << 23;
    f32::from_bits(bits) * p
}

#[allow(clippy::type_complexity)]
fn render_tilted(
    fill: TiltFill<'_>,
    width: f32,
    height: f32,
    pad_x: f32,
    pad_y: f32,
    corner_radius: f32,
    sample: TiltSample,
) -> Option<(
    Arc<RenderImage>,
    Point<f32>,
    Point<f32>,
    Point<f32>,
    Point<f32>,
)> {
    let out_w = (width + pad_x * 2.).round().max(2.) as usize;
    let out_h = (height + pad_y * 2.).round().max(2.) as usize;
    let ox = out_w as f32 * 0.5;
    let oy = out_h as f32 * 0.5;
    let fwd = homography(width, height, ox, oy, sample);
    let inv = fwd.inverse()?;

    let tl = fwd.project(-1., -1.);
    let tr = fwd.project(1., -1.);
    let br = fwd.project(1., 1.);
    let bl = fwd.project(-1., 1.);
    let ctr = fwd.project(0., 0.);
    let min_x = tl.0.min(tr.0).min(br.0).min(bl.0).floor().max(0.) as usize;
    let max_x = tl.0.max(tr.0).max(br.0).max(bl.0).ceil().min(out_w as f32) as usize;
    let min_y = tl.1.min(tr.1).min(br.1).min(bl.1).floor().max(0.) as usize;
    let max_y = tl.1.max(tr.1).max(br.1).max(bl.1).ceil().min(out_h as f32) as usize;

    let mut out = vec![0_u8; out_w * out_h * 4];
    let hw = width * 0.5;
    let hh = height * 0.5;
    let r = corner_radius.min(hw).min(hh);
    let inner_x = hw - r;
    let inner_y = hh - r;
    let spec_u = sample.x * 0.65;
    let spec_v = sample.y * 0.65;
    let sheen_scale = sample.hover * 16.;
    let shade_x = sample.hover * 0.045 * sample.x;
    let shade_y = sample.hover * 0.045 * sample.y;
    let m = inv.0;

    #[inline(always)]
    fn corner_edge_alpha(u: f32, v: f32, hw: f32, hh: f32, inner_x: f32, inner_y: f32, r: f32) -> f32 {
        let qx = u.abs() * hw - inner_x;
        let qy = v.abs() * hh - inner_y;
        let dist = if qx <= 0. && qy <= 0. {
            qx.max(qy) - r
        } else if qx > 0. && qy > 0. {
            (qx * qx + qy * qy).sqrt() - r
        } else {
            qx.max(qy) - r
        };
        if dist >= 0.75 {
            0.
        } else if dist <= -0.6 {
            1.
        } else {
            (0.6 - dist) * (1. / 1.2)
        }
    }

    match fill {
        TiltFill::Solid(rgb) => {
            let (sb, sg, sr) = rgb_to_bgr(rgb);
            for y in min_y..max_y {
                let py = y as f32 + 0.5;
                let x0 = min_x as f32 + 0.5;
                let mut nu = m[0][0] * x0 + m[0][1] * py + m[0][2];
                let mut nv = m[1][0] * x0 + m[1][1] * py + m[1][2];
                let mut nw = m[2][0] * x0 + m[2][1] * py + m[2][2];
                let row = &mut out[y * out_w * 4..(y + 1) * out_w * 4];
                for x in min_x..max_x {
                    let inv_w = 1. / nw;
                    let u = nu * inv_w;
                    let v = nv * inv_w;
                    nu += m[0][0];
                    nv += m[1][0];
                    nw += m[2][0];
                    if u.abs() > 1.03 || v.abs() > 1.03 {
                        continue;
                    }
                    let edge_alpha = corner_edge_alpha(u, v, hw, hh, inner_x, inner_y, r);
                    if edge_alpha <= 0. {
                        continue;
                    }
                    let du = u - spec_u;
                    let dv = v - spec_v;
                    let sheen = sheen_scale * fast_neg_exp(-(du * du + dv * dv) * 1.45);
                    let shade = 1. + u * shade_x + v * shade_y;
                    let dst = x * 4;
                    row[dst] = ((sb * shade + sheen).clamp(0., 255.) + 0.5) as u8;
                    row[dst + 1] = ((sg * shade + sheen).clamp(0., 255.) + 0.5) as u8;
                    row[dst + 2] = ((sr * shade + sheen).clamp(0., 255.) + 0.5) as u8;
                    row[dst + 3] = (255. * edge_alpha + 0.5) as u8;
                }
            }
        }
        TiltFill::Image {
            source,
            saturation,
            art_height,
            bg_rgb,
        } => {
            let src_size = source.size(0);
            let src_w = usize::try_from(src_size.width.0).ok()?;
            let src_h = usize::try_from(src_size.height.0).ok()?;
            let src = source.as_bytes(0)?;
            if src_w < 2 || src_h < 2 || src.len() < src_w * src_h * 4 {
                return None;
            }
            let art_fraction = (art_height / height.max(1.)).clamp(0., 1.);
            let inv_art_fraction = 1. / art_fraction.max(1e-4);
            let bg_bgr = bg_rgb.map(rgb_to_bgr);
            let max_sx = (src_w - 1) as f32;
            let max_sy = (src_h - 1) as f32;
            let max_ix = src_w - 2;
            let max_iy = src_h - 2;
            let src_stride = src_w * 4;
            let apply_dim = saturation < 1.;
            let dim_scale = (1. - saturation) * (85. / 255.);

            for y in min_y..max_y {
                let py = y as f32 + 0.5;
                let x0 = min_x as f32 + 0.5;
                let mut nu = m[0][0] * x0 + m[0][1] * py + m[0][2];
                let mut nv = m[1][0] * x0 + m[1][1] * py + m[1][2];
                let mut nw = m[2][0] * x0 + m[2][1] * py + m[2][2];
                let row = &mut out[y * out_w * 4..(y + 1) * out_w * 4];

                for x in min_x..max_x {
                    let inv_w = 1. / nw;
                    let u = nu * inv_w;
                    let v = nv * inv_w;
                    nu += m[0][0];
                    nv += m[1][0];
                    nw += m[2][0];

                    if u.abs() > 1.03 || v.abs() > 1.03 {
                        continue;
                    }
                    let edge_alpha = corner_edge_alpha(u, v, hw, hh, inner_x, inner_y, r);
                    if edge_alpha <= 0. {
                        continue;
                    }

                    let ty = v * 0.5 + 0.5;
                    let (mut b, mut g, mut red, a) = if let Some((bg_b, bg_g, bg_r)) = bg_bgr
                        && ty >= art_fraction
                    {
                        (bg_b, bg_g, bg_r, 255.)
                    } else {
                        let art_v = if bg_bgr.is_some() {
                            (ty * inv_art_fraction).clamp(0., 1.)
                        } else {
                            ty.clamp(0., 1.)
                        };
                        let sx = ((u * 0.5 + 0.5) * max_sx).clamp(0., max_sx);
                        let sy = (art_v * max_sy).clamp(0., max_sy);
                        let ix = (sx as usize).min(max_ix);
                        let iy = (sy as usize).min(max_iy);
                        let fx = sx - ix as f32;
                        let fy = sy - iy as f32;
                        let one_fx = 1. - fx;
                        let one_fy = 1. - fy;
                        let w00 = one_fx * one_fy;
                        let w10 = fx * one_fy;
                        let w01 = one_fx * fy;
                        let w11 = fx * fy;
                        let p00 = iy * src_stride + ix * 4;
                        let p01 = p00 + src_stride;
                        let top = &src[p00..p00 + 8];
                        let bot = &src[p01..p01 + 8];

                        let mut b = top[0] as f32 * w00
                            + top[4] as f32 * w10
                            + bot[0] as f32 * w01
                            + bot[4] as f32 * w11;
                        let mut g = top[1] as f32 * w00
                            + top[5] as f32 * w10
                            + bot[1] as f32 * w01
                            + bot[5] as f32 * w11;
                        let mut red = top[2] as f32 * w00
                            + top[6] as f32 * w10
                            + bot[2] as f32 * w01
                            + bot[6] as f32 * w11;
                        let mut a = top[3] as f32 * w00
                            + top[7] as f32 * w10
                            + bot[3] as f32 * w01
                            + bot[7] as f32 * w11;

                        if let Some((bg_b, bg_g, bg_r)) = bg_bgr {
                            let alpha = a * (1. / 255.);
                            let inv_a = 1. - alpha;
                            b = b * alpha + bg_b * inv_a;
                            g = g * alpha + bg_g * inv_a;
                            red = red * alpha + bg_r * inv_a;
                            a = 255.;
                        }

                        if apply_dim {
                            let gray = 0.2126 * red + 0.7152 * g + 0.0722 * b;
                            red = gray + (red - gray) * saturation;
                            g = gray + (g - gray) * saturation;
                            b = gray + (b - gray) * saturation;
                            let grad = if art_v <= 0.75 {
                                1.
                            } else {
                                ((1. - art_v) * 4.).clamp(0., 1.)
                            };
                            let dim_alpha = dim_scale * grad;
                            let inv_d = 1. - dim_alpha;
                            red = red * inv_d + 2. * dim_alpha;
                            g = g * inv_d + 11. * dim_alpha;
                            b = b * inv_d + 7. * dim_alpha;
                        }
                        (b, g, red, a)
                    };

                    let du = u - spec_u;
                    let dv = v - spec_v;
                    let sheen = sheen_scale * fast_neg_exp(-(du * du + dv * dv) * 1.45);
                    let shade = 1. + u * shade_x + v * shade_y;
                    b = (b * shade + sheen).clamp(0., 255.);
                    g = (g * shade + sheen).clamp(0., 255.);
                    red = (red * shade + sheen).clamp(0., 255.);

                    let dst = x * 4;
                    row[dst] = (b + 0.5) as u8;
                    row[dst + 1] = (g + 0.5) as u8;
                    row[dst + 2] = (red + 0.5) as u8;
                    row[dst + 3] = (a * edge_alpha + 0.5) as u8;
                }
            }
        }
    }

    let image = image_codec::RgbaImage::from_raw(out_w as u32, out_h as u32, out)?;
    let render = Arc::new(RenderImage::new(vec![image_codec::Frame::new(image)]));
    let top_left = point(tl.0 - pad_x, tl.1 - pad_y);
    let bottom_left = point(bl.0 - pad_x, bl.1 - pad_y);
    let bottom_right = point(br.0 - pad_x, br.1 - pad_y);
    let center = point(ctr.0 - pad_x, ctr.1 - pad_y);
    Some((render, top_left, bottom_left, bottom_right, center))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn perspective_tilts_hovered_corner_closer_and_enlarges_without_distortion() {
        let sample = TiltSample {
            x: 1.,
            y: -1.,
            hover: 1.,
            color: 1.,
        };
        let fwd = homography(200., 300., 150., 225., sample);
        let inv = fwd.inverse().expect("invertible");

        let tl = fwd.project(-1., -1.);
        let tr = fwd.project(1., -1.);
        let br = fwd.project(1., 1.);
        let bl = fwd.project(-1., 1.);

        let right_height = br.1 - tr.1;
        let left_height = bl.1 - tl.1;
        assert!(right_height > left_height);

        let top_width = tr.0 - tl.0;
        let bottom_width = br.0 - bl.0;
        assert!(top_width > bottom_width);

        let (u, v) = inv.project(tr.0, tr.1);
        assert!((u - 1.).abs() < 1e-4 && (v + 1.).abs() < 1e-4);
    }

    #[test]
    fn render_tilted_warps_image_and_anti_aliases_corners() {
        let source = RenderImage::new(vec![image_codec::Frame::new(
            image_codec::RgbaImage::from_pixel(64, 96, image_codec::Rgba([200, 120, 40, 255])),
        )]);
        let (warped, tl, bl, br, ctr) = render_tilted(
            TiltFill::Image {
                source: &source,
                saturation: 1.,
                art_height: 150.,
                bg_rgb: None,
            },
            100.,
            150.,
            10.,
            15.,
            10.,
            TiltSample {
                x: 0.8,
                y: -0.6,
                hover: 1.,
                color: 1.,
            },
        )
        .expect("warped");
        let size = warped.size(0);
        let w = size.width.0 as usize;
        let h = size.height.0 as usize;
        let bytes = warped.as_bytes(0).unwrap();
        assert_eq!(bytes[3], 0);
        let center_idx = ((h / 2) * w + (w / 2)) * 4;
        assert_eq!(bytes[center_idx + 3], 255);
        assert!(tl.x < 4. && br.x > 96.);
        assert!(bl.x < 6. && bl.y > 144.);
        assert!((ctr.x - 50.).abs() < 6. && (ctr.y - 75.).abs() < 6.);

        let (gray, _, _, _, _) = render_tilted(
            TiltFill::Image {
                source: &source,
                saturation: 0.,
                art_height: 150.,
                bg_rgb: None,
            },
            100.,
            150.,
            10.,
            15.,
            10.,
            TiltSample {
                x: 0.,
                y: 0.,
                hover: 0.5,
                color: 0.,
            },
        )
        .expect("gray");
        let gbytes = gray.as_bytes(0).unwrap();
        let spread_full = (bytes[center_idx] as i32 - bytes[center_idx + 2] as i32).abs();
        let spread_gray = (gbytes[center_idx] as i32 - gbytes[center_idx + 2] as i32).abs();
        assert!(spread_full > 100 && spread_gray < 10);

        let (solid, _, _, _, _) = render_tilted(
            TiltFill::Solid(0x181818),
            100.,
            150.,
            10.,
            15.,
            10.,
            TiltSample {
                x: 0.5,
                y: 0.5,
                hover: 1.,
                color: 1.,
            },
        )
        .expect("solid");
        let sbytes = solid.as_bytes(0).unwrap();
        assert_eq!(sbytes[3], 0);
        assert_eq!(sbytes[center_idx + 3], 255);
    }

    #[test]
    fn render_tilted_composites_titled_mod_cover_over_solid_band() {
        let mut pixels =
            image_codec::RgbaImage::from_pixel(64, 64, image_codec::Rgba([220, 100, 30, 255]));
        for x in 0..64 {
            for y in 48..64 {
                pixels.put_pixel(x, y, image_codec::Rgba([220, 100, 30, 0]));
            }
        }
        let source = RenderImage::new(vec![image_codec::Frame::new(pixels)]);
        let (warped, tl, bl, br, _) = render_tilted(
            TiltFill::Image {
                source: &source,
                saturation: 1.,
                art_height: 100.,
                bg_rgb: Some(0x141414),
            },
            160.,
            150.,
            16.,
            15.,
            10.,
            TiltSample {
                x: 0.4,
                y: -0.3,
                hover: 1.,
                color: 1.,
            },
        )
        .expect("titled warped");
        let size = warped.size(0);
        let w = size.width.0 as usize;
        let h = size.height.0 as usize;
        let bytes = warped.as_bytes(0).unwrap();
        assert_eq!(bytes[3], 0);
        let art_idx = ((h / 4) * w + (w / 2)) * 4;
        assert_eq!(bytes[art_idx + 3], 255);
        assert!(bytes[art_idx] > 150 && bytes[art_idx + 2] < 80);
        let band_idx = ((h * 4 / 5) * w + (w / 2)) * 4;
        assert_eq!(bytes[band_idx + 3], 255);
        assert!((bytes[band_idx] as i32 - bytes[band_idx + 2] as i32).abs() <= 2);
        assert!(tl.x < 10. && bl.x < 10. && br.x > 150.);
    }

    #[test]
    fn spring_settles_and_evicts_after_leave() {
        let mut tilt = CardTilt::default();
        let t0 = Instant::now();
        tilt.entries.push(Entry {
            id: 7,
            target_x: 0.,
            target_y: 0.,
            target_hover: 0.,
            target_color: 0.,
            cur_x: 0.5,
            cur_y: -0.5,
            cur_hover: 1.,
            cur_color: 1.,
            source: CachedSource::None,
            cached_key: (0, 0, 0, 0, 0, 0),
            warped: None,
            top_left: point(0., 0.),
            bottom_left: point(0., 0.),
            bottom_right: point(0., 0.),
            center: point(0., 0.),
        });
        tilt.last_tick = Some(t0);
        let t_50ms = t0 + Duration::from_millis(50);
        assert!(tilt.step(t_50ms));
        let mid = tilt.sample(7).expect("still settling tilt at 50ms");
        assert_eq!(mid.color, 0.);
        assert!(mid.hover > 0.2);

        let mut t = t_50ms;
        for _ in 0..40 {
            t += Duration::from_millis(16);
            if !tilt.step(t) {
                break;
            }
        }
        assert!(tilt.sample(7).is_none());
        assert!(tilt.entries.is_empty());
    }

    #[test]
    fn fast_neg_exp_matches_std_exp_within_sub_lsb_error() {
        for i in 0..=1000 {
            let x = -(i as f32) * 0.01;
            let approx = fast_neg_exp(x);
            let exact = x.exp();
            assert!(
                (approx - exact).abs() < 0.002,
                "x={x}: approx={approx}, exact={exact}"
            );
        }
    }
}
