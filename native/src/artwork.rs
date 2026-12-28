use crate::{Launcher, backend::Backend};
use gpui::{Context, RenderImage, Window};
use raesir_backend::model::LibraryGame;
use std::{
    collections::{HashMap, HashSet},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

const CARD_CACHE_VERSION: &str = "finished-card-v10-cover-fill";
const DOWNLOADS: usize = 12;
const PREFETCH_DOWNLOADS: usize = 6;
const MAX_DOWNLOADS: usize = 24;
const DISK_LOADS: usize = 8;
const HOT_BYTES: usize = 128 * 1024 * 1024;
pub(crate) const LANDSCAPE_CARD_SIZE: (u32, u32) = (256, 144);

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(crate) enum CardShape {
    Source,
    Portrait,
    Landscape,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Disk,
    Download,
}

pub struct Job {
    lane: Lane,
    cancel: Arc<AtomicBool>,
    foreground: bool,
}

#[derive(Clone)]
pub(crate) struct Ready {
    pub poster: Option<Arc<RenderImage>>,
    pub title: Option<String>,
    pub background: Arc<RenderImage>,
    pub card: Arc<RenderImage>,
}

impl Ready {
    fn bytes(&self) -> usize {
        self.poster
            .iter()
            .chain([&self.background, &self.card])
            .map(|image| image.as_bytes(0).map_or(0, <[u8]>::len))
            .sum()
    }
}

struct CacheSlot {
    key: String,
    ready: Ready,
    bytes: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

#[derive(Default)]
pub struct Cache {
    index: HashMap<String, usize>,
    slots: Vec<Option<CacheSlot>>,
    free: Vec<usize>,
    head: Option<usize>,
    tail: Option<usize>,
    bytes: usize,
    retired: Vec<Arc<RenderImage>>,
    pub memory_hits: usize,
    pub disk_hits: usize,
    pub downloads: usize,
    pub peak_downloads: usize,
    pub peak_disk_loads: usize,
    pub cancelled_jobs: usize,
    viewport: Option<(usize, usize)>,
    up: bool,
}

impl Cache {
    pub(crate) fn peek(&self, key: &str) -> Option<Ready> {
        let &slot = self.index.get(key)?;
        self.slots[slot].as_ref().map(|entry| entry.ready.clone())
    }

    pub(crate) fn get(&mut self, key: &str) -> Option<Ready> {
        let &slot = self.index.get(key)?;
        self.move_to_tail(slot);
        self.memory_hits += 1;
        self.slots[slot].as_ref().map(|entry| entry.ready.clone())
    }

    pub(crate) fn insert(&mut self, key: String, ready: Ready) {
        if let Some(old_slot) = self.index.remove(&key) {
            self.unlink_and_retire(old_slot);
        }
        let bytes = ready.bytes();
        self.bytes += bytes;
        let prev = self.tail;
        let slot_idx = if let Some(reused) = self.free.pop() {
            self.slots[reused] = Some(CacheSlot {
                key: key.clone(),
                ready,
                bytes,
                prev,
                next: None,
            });
            reused
        } else {
            let idx = self.slots.len();
            self.slots.push(Some(CacheSlot {
                key: key.clone(),
                ready,
                bytes,
                prev,
                next: None,
            }));
            idx
        };
        if let Some(old_tail) = prev {
            self.slots[old_tail].as_mut().unwrap().next = Some(slot_idx);
        } else {
            self.head = Some(slot_idx);
        }
        self.tail = Some(slot_idx);
        self.index.insert(key, slot_idx);
        self.trim_to(HOT_BYTES);
    }

    pub(crate) fn trim_to(&mut self, budget: usize) {
        while self.bytes > budget {
            let Some(oldest) = self.head else {
                break;
            };
            let key = self.slots[oldest].as_ref().unwrap().key.clone();
            self.index.remove(&key);
            self.unlink_and_retire(oldest);
        }
    }

    fn move_to_tail(&mut self, slot: usize) {
        if self.tail == Some(slot) {
            return;
        }
        let (prev, next) = {
            let entry = self.slots[slot].as_ref().unwrap();
            (entry.prev, entry.next)
        };
        if let Some(p) = prev {
            self.slots[p].as_mut().unwrap().next = next;
        } else {
            self.head = next;
        }
        if let Some(n) = next {
            self.slots[n].as_mut().unwrap().prev = prev;
        }
        let old_tail = self.tail;
        if let Some(t) = old_tail {
            self.slots[t].as_mut().unwrap().next = Some(slot);
        } else {
            self.head = Some(slot);
        }
        let entry = self.slots[slot].as_mut().unwrap();
        entry.prev = old_tail;
        entry.next = None;
        self.tail = Some(slot);
    }

    fn unlink_and_retire(&mut self, slot: usize) {
        let Some(entry) = self.slots[slot].take() else {
            return;
        };
        self.free.push(slot);
        if let Some(p) = entry.prev {
            self.slots[p].as_mut().unwrap().next = entry.next;
        } else {
            self.head = entry.next;
        }
        if let Some(n) = entry.next {
            self.slots[n].as_mut().unwrap().prev = entry.prev;
        } else {
            self.tail = entry.prev;
        }
        self.bytes -= entry.bytes;
        if let Some(poster) = entry.ready.poster {
            self.retired.push(poster);
        }
        self.retired.extend([entry.ready.card, entry.ready.background]);
    }

    pub(crate) fn release_textures(&mut self, window: &mut Window) {
        self.retired.retain(|image| {
            if Arc::strong_count(image) > 1 {
                return true;
            }
            let _ = window.drop_image(image.clone());
            false
        });
    }
}

pub(crate) fn load_cancelable(
    backend: &Backend,
    game: &LibraryGame,
    shape: CardShape,
    cancel: &AtomicBool,
) -> Result<Ready, String> {
    let (ready, persist) = prepare(backend, game, shape, cancel)?;
    if let Some(persist) = persist {
        queue_persist(persist);
    }
    Ok(ready)
}

impl Cache {
    pub(crate) fn remove(&mut self, key: &str) {
        if let Some(slot) = self.index.remove(key) {
            self.unlink_and_retire(slot);
        }
    }
    pub(crate) fn clear(&mut self, window: &mut Window) {
        self.trim_to(0);
        for image in self.retired.drain(..) {
            let _ = window.drop_image(image);
        }
    }
}

/// Retain recent decoded cards and load the viewport before neighboring rows.
pub fn maintain(this: &mut Launcher, window: &mut Window, cx: &mut Context<Launcher>) {
    if this.details.is_some() {
        return;
    }
    let row = this.rows.logical_scroll_top().item_ix.saturating_sub(1);
    let rows = (this.viewport_height / this.row_height.max(1.)).ceil() as usize + 1;
    let first = (row * this.columns).min(this.visible.len());
    let after = ((row + rows) * this.columns).min(this.visible.len());
    if let Some((previous, _)) = this.artwork_cache.viewport
        && first != previous
    {
        this.artwork_cache.up = first < previous;
    }
    let up = this.artwork_cache.up;
    let start = row.saturating_sub(if up { 8 } else { 2 }) * this.columns;
    let end = ((row + rows + if up { 2 } else { 8 }) * this.columns).min(this.visible.len());
    this.artwork_cache.viewport = Some((first, after));
    let store_mode = this.in_store_mode();
    let mut overlay_indices = if store_mode {
        Vec::new()
    } else {
        this.tierlist_artwork_indices(cx)
    };
    if !store_mode {
        for idx in this.stats_artwork_indices() {
            if !overlay_indices.contains(&idx) {
                overlay_indices.push(idx);
            }
        }
        if let Some(idx) = this.what_to_play_artwork_index()
            && !overlay_indices.contains(&idx)
        {
            overlay_indices.push(idx);
        }
    }
    let active_games = this.active_games();
    let mut foreground: HashSet<String> = this.visible[first..after]
        .iter()
        .filter_map(|i| active_games.get(*i).map(|g| job_key(store_mode, &g.source.key)))
        .collect();
    foreground.extend(this.downloads_visible.iter().cloned());
    for &idx in &overlay_indices {
        if let Some(g) = this.games.get(idx) {
            foreground.insert(job_key(false, &g.source.key));
        }
    }
    let mut keep: HashSet<_> = this
        .visible
        .get(start..end)
        .unwrap_or_default()
        .iter()
        .copied()
        .collect();
    if !store_mode {
        for (index, game) in active_games.iter().enumerate() {
            if this.downloads_visible.contains(&game.source.key) {
                keep.insert(index);
            }
        }
        keep.extend(overlay_indices.iter().copied());
    }
    let mut wanted: HashMap<String, usize> = this
        .visible
        .get(start..end)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .filter_map(|(offset, i)| {
            active_games
                .get(*i)
                .map(|g| (job_key(store_mode, &g.source.key), start + offset))
        })
        .collect();
    for key in &this.downloads_visible {
        wanted.entry(key.clone()).or_insert(first);
    }
    for &idx in &overlay_indices {
        if let Some(g) = this.games.get(idx) {
            wanted.entry(job_key(false, &g.source.key)).or_insert(0);
        }
    }
    let games = if store_mode {
        &mut this.store_games
    } else {
        &mut this.games
    };
    for (index, game) in games.iter_mut().enumerate() {
        if !keep.contains(&index) && (game.card_poster.is_some() || game.poster.is_some()) {
            game.poster = None;
            game.card_poster = None;
            this.artwork_attempted
                .remove(&job_key(store_mode, &game.source.key));
        }
    }
    for (key, job) in &mut this.artwork_pending {
        job.foreground = foreground.contains(key.as_str());
        if job.lane == Lane::Download
            && !wanted.contains_key(key.as_str())
            && !job.cancel.swap(true, Ordering::Relaxed)
        {
            this.artwork_cache.cancelled_jobs += 1;
        }
    }
    // Nearby prefetch may finish, but cannot crowd out the new viewport.
    let mut background: Vec<_> = this
        .artwork_pending
        .iter()
        .filter(|(_, job)| {
            job.lane == Lane::Download && !job.foreground && !job.cancel.load(Ordering::Relaxed)
        })
        .map(|(key, _)| {
            (
                key.clone(),
                wanted.get(key.as_str()).copied().unwrap_or(usize::MAX),
            )
        })
        .collect();
    background.sort_by_key(|(_, position)| {
        (
            if up {
                *position >= after
            } else {
                *position < first
            },
            position.abs_diff(first),
        )
    });
    for (key, _) in background.into_iter().skip(PREFETCH_DOWNLOADS) {
        if !this.artwork_pending[&key]
            .cancel
            .swap(true, Ordering::Relaxed)
        {
            this.artwork_cache.cancelled_jobs += 1;
        }
    }
    this.artwork_cache.release_textures(window);
    let mut indices: Vec<_> = this.visible[first..after].to_vec();
    if up {
        indices.extend(
            this.visible
                .get(start..first)
                .unwrap_or_default()
                .iter()
                .rev()
                .copied(),
        );
        indices.extend(
            this.visible
                .get(after..end)
                .unwrap_or_default()
                .iter()
                .copied(),
        );
    } else {
        indices.extend(
            this.visible
                .get(after..end)
                .unwrap_or_default()
                .iter()
                .copied(),
        );
        indices.extend(
            this.visible
                .get(start..first)
                .unwrap_or_default()
                .iter()
                .rev()
                .copied(),
        );
    }
    let foreground_len = after.saturating_sub(first);
    for index in overlay_indices {
        request_prioritized(this, index, true, true, cx);
    }
    for (pos, index) in indices.into_iter().enumerate() {
        request_prioritized(this, index, pos < foreground_len, false, cx);
    }
}

fn job_key(store_mode: bool, key: &str) -> String {
    if store_mode {
        format!("store:{key}")
    } else {
        key.to_owned()
    }
}

pub fn request(this: &mut Launcher, index: usize, cx: &mut Context<Launcher>) {
    request_prioritized(this, index, true, false, cx);
}

pub fn request_library(this: &mut Launcher, index: usize, cx: &mut Context<Launcher>) {
    request_prioritized(this, index, true, true, cx);
}

pub fn refresh_game_artwork(this: &mut Launcher, game_key: &str, cx: &mut Context<Launcher>) {
    for tracking in [game_key.to_owned(), format!("store:{game_key}")] {
        if let Some(job) = this.artwork_pending.remove(&tracking) {
            job.cancel.store(true, Ordering::Relaxed);
        }
        this.artwork_attempted.remove(&tracking);
    }
    if let Some(index) = this.games.iter().position(|g| g.source.key == game_key) {
        let cache_key = key(&this.games[index].source, CardShape::Source);
        this.artwork_cache.remove(&cache_key);
        this.games[index].poster = None;
        this.games[index].card_poster = None;
        let source = this.games[index].source.clone();
        if let Some(page) = &this.details
            && page.read(cx).game().key == game_key
        {
            let page_weak = page.downgrade();
            let backend = this.backend.clone();
            let reload_key = game_key.to_owned();
            cx.spawn(async move |this, cx| {
                let loaded = cx
                    .background_executor()
                    .spawn(async move {
                        let cancel = AtomicBool::new(false);
                        let ready = load_cancelable(&backend, &source, CardShape::Source, &cancel).ok()?;
                        let poster = ready
                            .poster
                            .clone()
                            .or_else(|| load_poster(&backend.cache, &source))?;
                        Some((ready, poster))
                    })
                    .await;
                if let Some((ready, poster)) = loaded {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(idx) = this
                            .games
                            .iter()
                            .position(|g| g.source.key == reload_key)
                        {
                            this.games[idx].poster = Some(poster.clone());
                            this.games[idx].card_poster = Some(ready.card.clone());
                        }
                        cx.notify();
                    });
                    let _ = page_weak.update(cx, |page, cx| {
                        page.update_cover(&reload_key, poster, cx);
                    });
                }
            })
            .detach();
        } else {
            request_library(this, index, cx);
        }
    }
}

fn request_prioritized(
    this: &mut Launcher,
    index: usize,
    foreground: bool,
    library_only: bool,
    cx: &mut Context<Launcher>,
) {
    if this.closing {
        return;
    }
    let store_target = !library_only && this.in_store_mode();
    let (tracking_key, cache_key, fallback_applies) = {
        let games = if store_target {
            &this.store_games
        } else {
            &this.games
        };
        let Some(game) = games.get(index) else {
            return;
        };
        if game.card_poster.is_some() {
            return;
        }
        let tracking_key = job_key(store_target, &game.source.key);
        if this.artwork_pending.contains_key(&tracking_key) {
            return;
        }
        (
            tracking_key,
            key(&game.source, CardShape::Source),
            raesir_backend::artwork::fallback_applies(&game.source),
        )
    };
    if let Some(ready) = this.artwork_cache.get(&cache_key) {
        apply(this, store_target, index, ready, cx);
        return;
    }
    if this.artwork_attempted.contains(&tracking_key) {
        return;
    }
    let lane = if prepared(&this.backend.cache, &cache_key, fallback_applies) {
        Lane::Disk
    } else {
        Lane::Download
    };
    let limit = if lane == Lane::Disk {
        DISK_LOADS
    } else if !foreground {
        PREFETCH_DOWNLOADS
    } else {
        DOWNLOADS
    };
    let mut lane_active = 0usize;
    let mut slot_active = 0usize;
    let mut total_downloads = 0usize;
    for job in this.artwork_pending.values() {
        if job.lane == Lane::Download {
            total_downloads += 1;
        }
        if job.lane == lane && !job.cancel.load(Ordering::Relaxed) {
            lane_active += 1;
            if lane == Lane::Disk || job.foreground == foreground {
                slot_active += 1;
            }
        }
    }
    if slot_active >= limit || (lane == Lane::Download && total_downloads >= MAX_DOWNLOADS) {
        return;
    }
    let (game_key, source) = {
        let games = if store_target {
            &this.store_games
        } else {
            &this.games
        };
        let Some(game) = games.get(index) else {
            return;
        };
        (game.source.key.clone(), game.source.clone())
    };
    this.artwork_attempted.insert(tracking_key.clone());
    let cancel = Arc::new(AtomicBool::new(false));
    this.artwork_pending.insert(
        tracking_key.clone(),
        Job {
            lane,
            cancel: cancel.clone(),
            foreground,
        },
    );
    let active = lane_active + 1;
    if lane == Lane::Disk {
        this.artwork_cache.peak_disk_loads = this.artwork_cache.peak_disk_loads.max(active);
    } else {
        this.artwork_cache.peak_downloads = this.artwork_cache.peak_downloads.max(active);
    }
    let backend = this.backend.clone();
    let (send, receive) = futures::channel::oneshot::channel();
    // Blocking HTTP gets dedicated bounded workers, independent of the UI and
    // GPUI's shared executor. Cached cards have a separate worker lane.
    let worker_source = source.clone();
    let worker_cancel = cancel.clone();
    spawn_worker(lane, move || {
        let result = if lane == Lane::Disk {
            load_cached_grid(&backend.cache, &worker_source, CardShape::Source)
        } else {
            prepare(&backend, &worker_source, CardShape::Source, &worker_cancel)
        };
        match result {
            Ok((ready, persist)) => {
                let _ = send.send(Ok(ready));
                if let Some(persist) = persist {
                    queue_persist(persist);
                }
            }
            Err(error) => {
                let _ = send.send(Err(error));
            }
        }
    });
    cx.spawn(async move |this, cx| {
        let result = receive.await;
        this.update(cx, |this, cx| {
            this.artwork_pending.remove(&tracking_key);
            if cancel.load(Ordering::Relaxed) {
                this.artwork_attempted.remove(&tracking_key);
            } else if let Ok(Ok(ready)) = result {
                if lane == Lane::Disk {
                    this.artwork_cache.disk_hits += 1;
                } else {
                    this.artwork_cache.downloads += 1;
                }
                this.artwork_cache.insert(cache_key.clone(), ready.clone());
                let games = if store_target {
                    &this.store_games
                } else {
                    &this.games
                };
                if let Some(index) = games.iter().position(|game| {
                    game.source.key == game_key && game.source.cover == source.cover
                }) {
                    apply(this, store_target, index, ready, cx);
                }
            } else if lane == Lane::Disk {
                // A damaged processed cache can be rebuilt without a retry loop.
                let (_, card_path) = paths(&this.backend.cache, &cache_key);
                let _ = fs::remove_file(card_path);
                let _ = fs::remove_file(fast_card_path(&this.backend.cache, &cache_key));
                this.artwork_attempted.remove(&tracking_key);
            }
            cx.notify();
        })
        .ok();
    })
    .detach();
}

fn apply(
    this: &mut Launcher,
    store_target: bool,
    index: usize,
    ready: Ready,
    cx: &mut Context<Launcher>,
) {
    let game_key = {
        let games = if store_target {
            &mut this.store_games
        } else {
            &mut this.games
        };
        let Some(game) = games.get_mut(index) else {
            return;
        };
        if let Some(poster) = ready.poster.clone() {
            game.poster = Some(poster);
        }
        game.card_poster = Some(ready.card);
        if game.title == game.source.id
            && let Some(title) = ready.title
            && title != game.title
        {
            game.set_title(title);
            let launcher = cx.weak_entity();
            cx.defer(move |cx| {
                launcher
                    .update(cx, |launcher, cx| launcher.refresh_title_matches(cx))
                    .ok();
            });
        }
        game.source.key.clone()
    };
    if let Some(page) = &this.details
        && let Some(poster) = ready.poster
    {
        page.update(cx, |page, cx| page.update_cover(&game_key, poster, cx));
    }
}

fn key(game: &LibraryGame, shape: CardShape) -> String {
    let mut hash = DefaultHasher::new();
    (
        CARD_CACHE_VERSION,
        &game.key,
        &game.cover,
        game.metadata_steam_appid,
        &game.metadata_launchbox_url,
    )
        .hash(&mut hash);
    if !matches!(shape, CardShape::Source) {
        (shape, "fit").hash(&mut hash);
    }
    if let Some(tag) = raesir_backend::artwork::cache_tag(game) {
        tag.hash(&mut hash);
    }
    if let Some(path) = &game.cover
        && let Ok(metadata) = fs::metadata(path)
    {
        metadata.modified().ok().hash(&mut hash);
        metadata.len().hash(&mut hash);
    }
    format!("{:016x}", hash.finish())
}
fn paths(cache: &Path, key: &str) -> (PathBuf, PathBuf) {
    let root = cache.join("thumbnails");
    (
        root.join(format!("{key}-v7.jpg")),
        root.join(format!("{key}-v7-card.png")),
    )
}
fn fast_card_path(cache: &Path, key: &str) -> PathBuf {
    cache.join("thumbnails").join(format!("{key}-v8.card"))
}
fn is_fresh_community(path: &Path) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < std::time::Duration::from_secs(86_400))
}
fn prepared(cache: &Path, key: &str, community: bool) -> bool {
    let fast = fast_card_path(cache, key);
    if fast.is_file() && (!community || is_fresh_community(&fast)) {
        return true;
    }
    let (poster, card) = paths(cache, key);
    poster.is_file() && card.is_file() && (!community || is_fresh_community(&poster))
}
fn spawn_worker(lane: Lane, job: impl FnOnce() + Send + 'static) {
    type JobFn = Box<dyn FnOnce() + Send + 'static>;
    fn make_pool(name: &'static str, threads: usize) -> mpsc::Sender<JobFn> {
        let (send, receive) = mpsc::channel::<JobFn>();
        let receive = Arc::new(Mutex::new(receive));
        for index in 0..threads {
            let receive = receive.clone();
            let _ = std::thread::Builder::new()
                .name(format!("{name}-{index}"))
                .spawn(move || {
                    loop {
                        let next = receive.lock().unwrap_or_else(|e| e.into_inner()).recv();
                        let Ok(job) = next else { break };
                        job();
                    }
                });
        }
        send
    }
    static DISK_POOL: LazyLock<mpsc::Sender<JobFn>> =
        LazyLock::new(|| make_pool("raesir-art-disk", DISK_LOADS));
    static DOWNLOAD_POOL: LazyLock<mpsc::Sender<JobFn>> =
        LazyLock::new(|| make_pool("raesir-art-dl", 16));
    let pool = match lane {
        Lane::Disk => &*DISK_POOL,
        Lane::Download => &*DOWNLOAD_POOL,
    };
    let _ = pool.send(Box::new(job));
}
#[derive(Clone, Default)]
pub(crate) struct HeroImages {
    pub hero: Option<Arc<RenderImage>>,
    pub logo: Option<Arc<RenderImage>>,
}

fn decode_scaled(path: &str, max_width: u32) -> Option<Arc<RenderImage>> {
    let bytes = fs::read(path).ok()?;
    let decoded = image_codec::load_from_memory(&bytes).ok()?;
    let scaled = if decoded.width() > max_width {
        let height = ((decoded.height() as f64 * max_width as f64) / decoded.width() as f64)
            .round()
            .max(1.) as u32;
        decoded.resize_exact(max_width, height, image_codec::imageops::FilterType::Triangle)
    } else {
        decoded
    };
    Some(render(scaled.into_rgba8()))
}

fn trim_wordmark_rgba(rgba: &image_codec::RgbaImage) -> Option<image_codec::RgbaImage> {
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut transparent_pixels = 0u64;
    for (x, y, px) in rgba.enumerate_pixels() {
        if px[3] > 16 {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        } else {
            transparent_pixels += 1;
        }
    }
    if min_x > max_x || min_y > max_y {
        return None;
    }
    let total = u64::from(w) * u64::from(h);
    if transparent_pixels * 100 < total * 15 {
        return None;
    }
    let tw = max_x - min_x + 1;
    let th = max_y - min_y + 1;
    if (tw as f32 / th as f32) < 1.35 {
        return None;
    }
    Some(image_codec::imageops::crop_imm(rgba, min_x, min_y, tw, th).to_image())
}

fn decode_wordmark_logo(path: &str, max_width: u32) -> Option<Arc<RenderImage>> {
    let bytes = fs::read(path).ok()?;
    let decoded = image_codec::load_from_memory(&bytes).ok()?.into_rgba8();
    let trimmed = trim_wordmark_rgba(&decoded)?;
    let scaled = if trimmed.width() > max_width {
        let height = ((trimmed.height() as f64 * max_width as f64) / trimmed.width() as f64)
            .round()
            .max(1.) as u32;
        image_codec::DynamicImage::ImageRgba8(trimmed)
            .resize_exact(max_width, height, image_codec::imageops::FilterType::Triangle)
            .into_rgba8()
    } else {
        trimmed
    };
    Some(render(scaled))
}

pub(crate) fn load_hero(backend: &Backend, game: &LibraryGame) -> HeroImages {
    let assets = backend.hero_assets(game);
    HeroImages {
        hero: assets.hero.as_deref().and_then(|p| decode_scaled(p, 1280)),
        logo: assets
            .logo
            .as_deref()
            .and_then(|p| decode_wordmark_logo(p, 560)),
    }
}

fn render(mut pixels: image_codec::RgbaImage) -> Arc<RenderImage> {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image_codec::Frame::new(pixels)]))
}
fn render_bgra(width: u32, height: u32, bytes: Vec<u8>) -> Option<Arc<RenderImage>> {
    let image = image_codec::RgbaImage::from_raw(width, height, bytes)?;
    Some(Arc::new(RenderImage::new(vec![image_codec::Frame::new(
        image,
    )])))
}
const FAST_CARD_MAGIC: &[u8; 4] = b"RSR8";

fn encode_fast_card(
    card: &RenderImage,
    background: &RenderImage,
    title: Option<&str>,
) -> Option<Vec<u8>> {
    let card_size = card.size(0);
    let bg_size = background.size(0);
    let (cw, ch) = (
        u16::try_from(card_size.width.0).ok()?,
        u16::try_from(card_size.height.0).ok()?,
    );
    let (bw, bh) = (
        u16::try_from(bg_size.width.0).ok()?,
        u16::try_from(bg_size.height.0).ok()?,
    );
    let card_bytes = card.as_bytes(0)?;
    let bg_bytes = background.as_bytes(0)?;
    let title_bytes = title.unwrap_or("").as_bytes();
    let title_len = u16::try_from(title_bytes.len()).ok()?;
    let mut raw = Vec::with_capacity(card_bytes.len() + bg_bytes.len());
    raw.extend_from_slice(card_bytes);
    raw.extend_from_slice(bg_bytes);
    let (codec, payload) = raesir_backend::util::compress_fast(&raw);
    let mut out = Vec::with_capacity(15 + title_bytes.len() + payload.len());
    out.extend_from_slice(FAST_CARD_MAGIC);
    out.push(codec);
    out.extend_from_slice(&cw.to_le_bytes());
    out.extend_from_slice(&ch.to_le_bytes());
    out.extend_from_slice(&bw.to_le_bytes());
    out.extend_from_slice(&bh.to_le_bytes());
    out.extend_from_slice(&title_len.to_le_bytes());
    out.extend_from_slice(title_bytes);
    out.extend_from_slice(&payload);
    Some(out)
}

fn decode_fast_card(bytes: &[u8]) -> Option<(Arc<RenderImage>, Arc<RenderImage>, Option<String>)> {
    if bytes.len() < 15 || &bytes[0..4] != FAST_CARD_MAGIC {
        return None;
    }
    let codec = bytes[4];
    let cw = u16::from_le_bytes([bytes[5], bytes[6]]) as usize;
    let ch = u16::from_le_bytes([bytes[7], bytes[8]]) as usize;
    let bw = u16::from_le_bytes([bytes[9], bytes[10]]) as usize;
    let bh = u16::from_le_bytes([bytes[11], bytes[12]]) as usize;
    let title_len = u16::from_le_bytes([bytes[13], bytes[14]]) as usize;
    let header_end = 15usize.checked_add(title_len)?;
    if bytes.len() < header_end || cw == 0 || ch == 0 || bw == 0 || bh == 0 {
        return None;
    }
    let title_str = std::str::from_utf8(&bytes[15..header_end]).ok()?;
    let title = (!title_str.is_empty()).then(|| title_str.to_owned());
    let card_len = cw.checked_mul(ch)?.checked_mul(4)?;
    let bg_len = bw.checked_mul(bh)?.checked_mul(4)?;
    let total_len = card_len.checked_add(bg_len)?;
    let mut raw = raesir_backend::util::decompress_fast(codec, &bytes[header_end..], total_len)?;
    let bg_bytes = raw.split_off(card_len);
    let card = render_bgra(cw as u32, ch as u32, raw)?;
    let background = render_bgra(bw as u32, bh as u32, bg_bytes)?;
    Some((card, background, title))
}

fn atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("No thumbnail directory")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temp.write_all(bytes).map_err(|e| e.to_string())?;
    temp.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn load_poster(cache: &Path, game: &LibraryGame) -> Option<Arc<RenderImage>> {
    let key = key(game, CardShape::Source);
    let (poster, _) = paths(cache, &key);
    let image = image_codec::open(&poster).ok()?;
    Some(render(image.to_rgba8()))
}

fn ready(
    image: image_codec::DynamicImage,
    card: image_codec::RgbaImage,
    title: Option<String>,
) -> Ready {
    let background = crate::backdrop::preview(&image);
    Ready {
        poster: Some(render(image.to_rgba8())),
        card: render(card),
        background,
        title,
    }
}
fn load_cached_grid(
    cache: &Path,
    game: &LibraryGame,
    shape: CardShape,
) -> Result<(Ready, Option<Persist>), String> {
    let key = key(game, shape);
    let community = raesir_backend::artwork::fallback_applies(game);
    if !prepared(cache, &key, community) {
        return Err("Thumbnail needs refreshing".into());
    }
    let fast_path = fast_card_path(cache, &key);
    if fast_path.is_file()
        && (!community || is_fresh_community(&fast_path))
        && let Ok(bytes) = fs::read(&fast_path)
        && let Some((card, background, title)) = decode_fast_card(&bytes)
    {
        return Ok((
            Ready {
                poster: None,
                card,
                background,
                title,
            },
            None,
        ));
    }
    // Upgrade legacy PNG + JPEG cache once and persist the fast binary card.
    let loaded = load_cached_legacy(cache, &key)?;
    let persist = Persist::fast_only(fast_path, loaded.card.clone(), loaded.background.clone(), loaded.title.clone());
    Ok((
        Ready {
            poster: None,
            card: loaded.card,
            background: loaded.background,
            title: loaded.title,
        },
        Some(persist),
    ))
}
fn load_cached(cache: &Path, game: &LibraryGame, shape: CardShape) -> Result<Ready, String> {
    let key = key(game, shape);
    let community = raesir_backend::artwork::fallback_applies(game);
    if !prepared(cache, &key, community) {
        return Err("Thumbnail needs refreshing".into());
    }
    let fast_path = fast_card_path(cache, &key);
    if fast_path.is_file()
        && (!community || is_fresh_community(&fast_path))
        && let Ok(bytes) = fs::read(&fast_path)
        && let Some((card, background, title)) = decode_fast_card(&bytes)
    {
        let (poster_path, _) = paths(cache, &key);
        if let Ok(image) = image_codec::open(&poster_path) {
            return Ok(Ready {
                poster: Some(render(image.to_rgba8())),
                card,
                background,
                title,
            });
        }
    }
    load_cached_legacy(cache, &key)
}
fn load_cached_legacy(cache: &Path, key: &str) -> Result<Ready, String> {
    let (poster, card) = paths(cache, key);
    let image = image_codec::open(&poster).map_err(|e| e.to_string())?;
    let card = image_codec::open(card)
        .map_err(|e| e.to_string())?
        .into_rgba8();
    let title = fs::read(poster.with_extension("json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Option<String>>(&b).ok())
        .flatten();
    Ok(ready(image, card, title))
}
fn atomic_image(
    path: &Path,
    image: &image_codec::DynamicImage,
    format: image_codec::ImageFormat,
) -> Result<(), String> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, format)
        .map_err(|e| e.to_string())?;
    atomic_bytes(path, bytes.get_ref())
}

struct Persist {
    poster: Option<(PathBuf, image_codec::DynamicImage)>,
    fast_path: PathBuf,
    card: Arc<RenderImage>,
    background: Arc<RenderImage>,
    title: Option<String>,
}
impl Persist {
    fn fast_only(
        fast_path: PathBuf,
        card: Arc<RenderImage>,
        background: Arc<RenderImage>,
        title: Option<String>,
    ) -> Self {
        Self {
            poster: None,
            fast_path,
            card,
            background,
            title,
        }
    }
    fn write(self) {
        if let Some((poster_path, image)) = self.poster {
            let _ = atomic_image(
                &poster_path,
                &image_codec::DynamicImage::ImageRgb8(image.to_rgb8()),
                image_codec::ImageFormat::Jpeg,
            );
        }
        if let Some(encoded) = encode_fast_card(&self.card, &self.background, self.title.as_deref()) {
            let _ = atomic_bytes(&self.fast_path, &encoded);
        }
    }
}
fn queue_persist(job: Persist) {
    static WRITER: LazyLock<mpsc::SyncSender<Persist>> = LazyLock::new(|| {
        let (send, receive) = mpsc::sync_channel::<Persist>(32);
        let receive = Arc::new(Mutex::new(receive));
        for _ in 0..2 {
            let receive = receive.clone();
            std::thread::Builder::new()
                .name("raesir-thumb-cache".into())
                .spawn(move || {
                    loop {
                        let next = receive.lock().unwrap_or_else(|e| e.into_inner()).recv();
                        let Ok(job) = next else { break };
                        job.write();
                    }
                })
                .expect("thumbnail cache writer");
        }
        send
    });
    // A full writer queue must never hold up first paint or scrolling.
    let _ = WRITER.try_send(job);
}
fn prepare(
    backend: &Backend,
    game: &LibraryGame,
    shape: CardShape,
    cancel: &AtomicBool,
) -> Result<(Ready, Option<Persist>), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Artwork request superseded".into());
    }
    if let Ok(ready) = load_cached(&backend.cache, game, shape) {
        return Ok((ready, None));
    }
    let art = backend.artwork_cancelable(game, cancel)?;
    if cancel.load(Ordering::Relaxed) {
        return Err("Artwork request superseded".into());
    }
    let (max_w, max_h) = match shape {
        CardShape::Source => (384, 576),
        CardShape::Portrait | CardShape::Landscape => (256, 384),
    };
    let decoded = image_codec::ImageReader::open(&art.path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    if cancel.load(Ordering::Relaxed) {
        return Err("Artwork request superseded".into());
    }
    let fitted = fit_card_image(&decoded, shape);
    let card = match shape {
        CardShape::Source => fitted,
        CardShape::Portrait | CardShape::Landscape => card_pixels(&fitted),
    };
    let image = decoded.thumbnail(max_w, max_h);
    let cache_key = key(game, shape);
    let (poster, _) = paths(&backend.cache, &cache_key);
    let fast_path = fast_card_path(&backend.cache, &cache_key);
    let ready = ready(image.clone(), card, art.title.clone());
    Ok((
        ready.clone(),
        Some(Persist {
            poster: Some((poster, image)),
            fast_path,
            card: ready.card,
            background: ready.background,
            title: art.title,
        }),
    ))
}
#[cfg(any(test, feature = "benchmark"))]
pub(crate) fn load(backend: &Backend, game: &LibraryGame) -> Result<Ready, String> {
    let (ready, persist) = prepare(backend, game, CardShape::Source, &AtomicBool::new(false))?;
    if let Some(persist) = persist {
        persist.write();
    }
    Ok(ready)
}

/// A small blurred copy that keeps the image's proportions, so drawing it with
/// `ObjectFit::Cover` behind a letterboxed image continues its colors and shapes.
pub(crate) fn blurred_render(image: &RenderImage) -> Option<Arc<RenderImage>> {
    let size = image.size(0);
    // RenderImage stores BGRA. Resize and blur keep channels in the same order.
    let pixels = image_codec::RgbaImage::from_raw(
        size.width.0 as u32,
        size.height.0 as u32,
        image.as_bytes(0)?.to_vec(),
    )?;
    let small = image_codec::DynamicImage::ImageRgba8(pixels)
        .resize(64, 64, image_codec::imageops::FilterType::Triangle)
        .into_rgba8();
    let blurred = image_codec::imageops::fast_blur(&small, 3.);
    Some(Arc::new(RenderImage::new(vec![image_codec::Frame::new(
        blurred,
    )])))
}

fn fit_card_image(image: &image_codec::DynamicImage, shape: CardShape) -> image_codec::RgbaImage {
    let (width, height) = match shape {
        CardShape::Source => (384, 576),
        CardShape::Portrait => (256, 384),
        CardShape::Landscape => LANDSCAPE_CARD_SIZE,
    };
    image
        .resize_to_fill(width, height, image_codec::imageops::FilterType::Triangle)
        .into_rgba8()
}

fn card_pixels(source: &image_codec::RgbaImage) -> image_codec::RgbaImage {
    let mut image = source.clone();
    let width = image.width();
    let height = image.height();
    let start = height * 3 / 4;
    let strip = image_codec::imageops::crop_imm(source, 0, start, width, height - start).to_image();
    let blurred = image_codec::imageops::fast_blur(&strip, width as f32 / 48.);
    let span = (height - start - 1).max(1) as f32;
    let row_bytes = width as usize * 4;
    let dst_raw = image.as_mut();
    let blur_raw = blurred.as_raw();
    for y in start..height {
        let t = (y - start) as f32 / span;
        let blur = t * t * (3. - 2. * t);
        let inv_blur = 1. - blur;
        let fade = ((t - 0.35) / 0.65).clamp(0., 1.);
        let alpha = 1. - fade * fade * (3. - 2. * fade);
        let dst_row = &mut dst_raw[y as usize * row_bytes..(y as usize + 1) * row_bytes];
        let src_row = &blur_raw[(y - start) as usize * row_bytes..(y - start + 1) as usize * row_bytes];
        for (dp, sp) in dst_row.chunks_exact_mut(4).zip(src_row.chunks_exact(4)) {
            dp[0] = (dp[0] as f32 * inv_blur + sp[0] as f32 * blur + 0.5) as u8;
            dp[1] = (dp[1] as f32 * inv_blur + sp[1] as f32 * blur + 0.5) as u8;
            dp[2] = (dp[2] as f32 * inv_blur + sp[2] as f32 * blur + 0.5) as u8;
            dp[3] = (dp[3] as f32 * alpha + 0.5) as u8;
        }
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Ready {
        let image = render(image_codec::RgbaImage::from_pixel(
            4,
            6,
            image_codec::Rgba([10, 30, 90, 255]),
        ));
        Ready {
            poster: Some(image.clone()),
            card: image.clone(),
            background: image,
            title: None,
        }
    }

    #[test]
    fn warm_cache_reuses_render_ids_and_evicts_least_recently_used_within_budget() {
        let mut cache = Cache::default();
        let a = sample();
        let id = a.card.id;
        let bytes = a.bytes();
        cache.insert("a".into(), a);
        cache.insert("b".into(), sample());
        assert_eq!(cache.get("a").unwrap().card.id, id);
        cache.insert("c".into(), sample());
        cache.trim_to(bytes * 2);
        assert!(cache.get("b").is_none());
        assert_eq!(cache.get("a").unwrap().card.id, id);
        assert!(cache.bytes <= bytes * 2);
        cache.remove("a");
        assert!(cache.peek("a").is_none());
        cache.insert("d".into(), sample());
        cache.insert("e".into(), sample());
        cache.trim_to(bytes * 2);
        assert!(cache.peek("c").is_none());
        assert!(cache.peek("d").is_some());
        assert!(cache.peek("e").is_some());
    }

    #[test]
    fn cards_enlarge_centered_to_fill_target_ratio_without_letterboxing() {
        let source = image_codec::DynamicImage::ImageRgba8(image_codec::RgbaImage::from_fn(
            120,
            160,
            |_, y| image_codec::Rgba([y as u8, 40, 200, 255]),
        ));
        let game = raesir_backend::catalog::entry("media", "mod", "", vec![], "fixture");
        let original = key(&game, CardShape::Source);
        let portrait = key(&game, CardShape::Portrait);
        let landscape = key(&game, CardShape::Landscape);
        assert_ne!(original, portrait);
        assert_ne!(original, landscape);
        assert_ne!(portrait, landscape);

        let full = fit_card_image(&source, CardShape::Source);
        assert_eq!(full.dimensions(), (384, 576));
        assert_eq!(full.get_pixel(0, 0)[3], 255);
        assert_eq!(full.get_pixel(192, 575)[3], 255);
        assert_eq!(full.get_pixel(192, 288)[0], 80);

        for (shape, height) in [(CardShape::Portrait, 384), (CardShape::Landscape, 144)] {
            let card = card_pixels(&fit_card_image(&source, shape));
            assert_eq!(card.dimensions(), (256, height));
            assert_eq!(card.get_pixel(128, 0)[3], 255);
            assert_eq!(card.get_pixel(128, height - 1)[3], 0);
        }
    }

    #[test]
    fn finished_card_disk_cache_preserves_faded_blur_and_loads_without_original_or_network() {
        let dir = tempfile::tempdir().unwrap();
        let mut game = raesir_backend::catalog::entry("steam", "42", "Fixture", vec![], "fixture");
        game.cover = Some("https://unreachable.invalid/portrait.jpg".into());
        let pixels =
            image_codec::RgbaImage::from_pixel(64, 96, image_codec::Rgba([15, 60, 130, 255]));
        let card = card_pixels(&pixels);
        assert_eq!(card.get_pixel(0, 0)[3], 255);
        assert_eq!(card.get_pixel(0, card.height() - 1)[3], 0);
        let key = key(&game, CardShape::Source);
        let (poster, card_path) = paths(dir.path(), &key);
        atomic_image(
            &poster,
            &image_codec::DynamicImage::ImageRgb8(
                image_codec::DynamicImage::ImageRgba8(pixels).to_rgb8(),
            ),
            image_codec::ImageFormat::Jpeg,
        )
        .unwrap();
        atomic_image(
            &card_path,
            &image_codec::DynamicImage::ImageRgba8(card.clone()),
            image_codec::ImageFormat::Png,
        )
        .unwrap();
        let modified = fs::metadata(&card_path).unwrap().modified().unwrap();
        let cached = load_cached(dir.path(), &game, CardShape::Source).unwrap();
        assert_eq!(cached.card.as_bytes(0), render(card).as_bytes(0));
        assert_eq!(
            fs::metadata(card_path).unwrap().modified().unwrap(),
            modified
        );
        assert!(prepared(dir.path(), &key, false));
    }

    #[test]
    fn community_art_invalidates_old_thumbnails_and_retries_fallbacks_after_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let game = raesir_backend::catalog::entry("steam", "319510", "FNAF", vec![], "fixture");
        let mut hash = DefaultHasher::new();
        (CARD_CACHE_VERSION, &game.key, &game.cover).hash(&mut hash);
        let old_key = format!("{:016x}", hash.finish());
        let new_key = key(&game, CardShape::Source);
        assert_ne!(old_key, new_key);
        let (poster, card) = paths(dir.path(), &new_key);
        fs::create_dir_all(poster.parent().unwrap()).unwrap();
        fs::write(&poster, b"prepared poster").unwrap();
        fs::write(&card, b"prepared card").unwrap();
        assert!(prepared(dir.path(), &new_key, true));
        assert!(!prepared(dir.path(), &old_key, false));
        let yesterday = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 86_400);
        fs::File::options()
            .write(true)
            .open(poster)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(yesterday))
            .unwrap();
        assert!(!prepared(dir.path(), &new_key, true));
        assert!(prepared(dir.path(), &new_key, false));
    }

    #[test]
    fn fast_binary_card_roundtrips_pixels_backdrop_and_title_without_jpeg_decode() {
        let dir = tempfile::tempdir().unwrap();
        let game = raesir_backend::catalog::entry("steam", "77", "77", vec![], "fixture");
        let pixels = image_codec::DynamicImage::ImageRgba8(image_codec::RgbaImage::from_pixel(
            64,
            96,
            image_codec::Rgba([40, 120, 200, 255]),
        ));
        let card = card_pixels(&pixels.to_rgba8());
        let expected = ready(pixels, card, Some("Resolved Title".into()));
        let fast_path = fast_card_path(dir.path(), &key(&game, CardShape::Source));
        Persist::fast_only(
            fast_path.clone(),
            expected.card.clone(),
            expected.background.clone(),
            expected.title.clone(),
        )
        .write();
        assert!(fast_path.is_file());
        let (loaded, upgrade) = load_cached_grid(dir.path(), &game, CardShape::Source).unwrap();
        assert!(upgrade.is_none());
        assert!(loaded.poster.is_none());
        assert_eq!(loaded.title.as_deref(), Some("Resolved Title"));
        assert_eq!(loaded.card.as_bytes(0), expected.card.as_bytes(0));
        assert_eq!(
            loaded.background.as_bytes(0),
            expected.background.as_bytes(0)
        );
    }

    #[test]
    fn wordmark_trim_crops_wide_transparent_logos_and_rejects_square_or_opaque_icons() {
        let mut wide_in_square =
            image_codec::RgbaImage::from_pixel(200, 200, image_codec::Rgba([0, 0, 0, 0]));
        for y in 80..120 {
            for x in 20..180 {
                wide_in_square.put_pixel(x, y, image_codec::Rgba([255, 255, 255, 255]));
            }
        }
        let cropped = trim_wordmark_rgba(&wide_in_square).expect("wide wordmark accepted");
        assert_eq!(cropped.dimensions(), (160, 40));

        let opaque_wide =
            image_codec::RgbaImage::from_pixel(240, 100, image_codec::Rgba([20, 40, 80, 255]));
        assert!(trim_wordmark_rgba(&opaque_wide).is_none());

        let mut square_emblem =
            image_codec::RgbaImage::from_pixel(200, 200, image_codec::Rgba([0, 0, 0, 0]));
        for y in 50..150 {
            for x in 50..150 {
                square_emblem.put_pixel(x, y, image_codec::Rgba([255, 200, 50, 255]));
            }
        }
        assert!(trim_wordmark_rgba(&square_emblem).is_none());
    }
}
