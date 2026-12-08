use super::*;
use crate::details::{ModCompatibilityGroup, ModCompatibilityItem, ModCompatibilityKind, safe_url};
use scraper::{ElementRef, Html, Node, Selector};
use serde_json::Value;
use std::collections::HashSet;

pub(super) const SOURCE: &str = "Hexium";
pub(super) const HOST: &str = "https://hexium.gg";
const INDEX_LIMIT: u64 = 128 * 1024 * 1024;
const CATALOG_TTL: Duration = Duration::from_secs(1800);
const PAGE_SIZE: usize = 40;

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Community {
    identifier: String,
    name: String,
}

/// Parses a `hexium:` mod ID into `(optional_community_slug, full_name)`.
///
/// Managed ECOSYSTEM games use `hexium:Owner-Name` (returns `(None, "Owner-Name")`).
/// Read-only discovery games use `hexium:<community>:Owner-Name`.
pub(super) fn parse_id(id: &str) -> Option<(Option<&str>, &str)> {
    let rest = id.strip_prefix("hexium:")?;
    if rest.is_empty() {
        return None;
    }
    if let Some((slug, full_name)) = rest.split_once(':') {
        (!slug.is_empty() && !full_name.is_empty() && !full_name.contains(':'))
            .then_some((Some(slug), full_name))
    } else {
        Some((None, rest))
    }
}

/// Returns the canonical `Owner-Name` identifier for a managed Hexium or Thunderstore ID.
pub(super) fn canonical_id(id: &str) -> &str {
    match parse_id(id) {
        Some((None, name)) => name,
        _ => id,
    }
}

pub(super) fn is_managed_id(id: &str) -> bool {
    matches!(parse_id(id), Some((None, _)))
}

pub(super) fn page_url(slug: &str, id: &str) -> String {
    if let Some((owner, name)) = id.split_once('-') {
        format!("https://{slug}.hexium.gg/mods/{owner}/{name}")
    } else {
        format!("https://{slug}.hexium.gg/")
    }
}

/// Combines two Thunderstore-format package indexes, preferring packages from
/// `primary` while pulling any missing dependency packages from `fallback`.
pub(super) fn merge_indexes(primary: &PackageIndex, fallback: &PackageIndex) -> PackageIndex {
    let mut seen = HashSet::with_capacity(primary.len());
    let mut merged = Vec::with_capacity(primary.len() + fallback.len());
    for i in 0..primary.len() {
        if let Some(pkg) = primary.get_package_at(i) {
            if let Some(name) = pkg.full_name.clone() {
                seen.insert(name);
            }
            merged.push(pkg);
        }
    }
    for i in 0..fallback.len() {
        if let Some(pkg) = fallback.get_package_at(i)
            && pkg
                .full_name
                .as_deref()
                .is_none_or(|name| !seen.contains(name))
        {
            merged.push(pkg);
        }
    }
    PackageIndex::from(merged)
}

/// Builds a package index where mods recorded as Hexium-sourced resolve from
/// `hexium` (falling back to `thunderstore`), while all other mods resolve from
/// `thunderstore` (falling back to `hexium`).
pub(super) fn merge_for_sources(
    hexium_mods: &std::collections::BTreeSet<String>,
    thunderstore: Option<&PackageIndex>,
    hexium: Option<&PackageIndex>,
) -> Option<PackageIndex> {
    match (thunderstore, hexium) {
        (None, None) => None,
        (Some(ts), None) => Some(ts.clone()),
        (None, Some(hx)) => Some(hx.clone()),
        (Some(ts), Some(hx)) => {
            let mut by_name: HashMap<String, thunderstore_engine::models::Package> =
                HashMap::with_capacity(ts.len() + hx.len());
            for i in 0..ts.len() {
                if let Some(pkg) = ts.get_package_at(i)
                    && let Some(name) = pkg.full_name.clone()
                {
                    by_name.insert(name, pkg);
                }
            }
            for i in 0..hx.len() {
                if let Some(pkg) = hx.get_package_at(i)
                    && let Some(name) = pkg.full_name.clone()
                    && (hexium_mods.contains(&name) || !by_name.contains_key(&name))
                {
                    by_name.insert(name, pkg);
                }
            }
            Some(PackageIndex::from(
                by_name.into_values().collect::<Vec<_>>(),
            ))
        }
    }
}

fn summarize(
    index: &PackageIndex,
    slug: &str,
    qualify_community: bool,
) -> Vec<Package> {
    let mut packages = (0..index.len())
        .filter_map(|i| {
            let package = index.get_package_at(i)?;
            let version = package.latest_version()?;
            if version.is_active == Some(false) {
                return None;
            }
            let full_name = package.full_name.as_ref()?;
            let (owner, _) = full_name.split_once('-')?;
            let id = if qualify_community {
                format!("hexium:{slug}:{full_name}")
            } else {
                format!("hexium:{full_name}")
            };
            let page = package
                .package_url
                .clone()
                .filter(|u| !u.is_empty())
                .unwrap_or_else(|| page_url(slug, full_name));
            Some(Package {
                id,
                name: package.name.clone().unwrap_or_else(|| full_name.clone()),
                owner: owner.into(),
                description: version.description.clone().unwrap_or_default(),
                version: version.version_number.clone().unwrap_or_default(),
                page,
                icon: version.icon.clone().unwrap_or_default(),
                downloads: package
                    .versions
                    .iter()
                    .map(|v| v.downloads.unwrap_or(0) as u64)
                    .sum(),
                deprecated: package.is_deprecated.unwrap_or(false),
                categories: package.categories.clone(),
                source: SOURCE.into(),
            })
        })
        .collect::<Vec<_>>();
    packages.sort_by(|a, b| {
        b.downloads
            .cmp(&a.downloads)
            .then_with(|| a.name.cmp(&b.name))
    });
    packages
}

fn parse_communities(data: &Value) -> Result<Vec<Community>, String> {
    let results = data["results"]
        .as_array()
        .ok_or_else(|| "Invalid Hexium community catalog".to_owned())?;
    Ok(results
        .iter()
        .filter_map(|item| {
            let identifier = item["identifier"].as_str()?.trim();
            let name = item["name"].as_str()?.trim();
            if identifier.is_empty() || name.is_empty() {
                return None;
            }
            Some(Community {
                identifier: identifier.to_owned(),
                name: name.to_owned(),
            })
        })
        .collect())
}

fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl Manager {
    fn hexium_communities(&self, refresh: bool) -> Result<Vec<Community>, String> {
        let url = format!("{HOST}/api/experimental/community/");
        let data = self.provider_json_ttl(
            &url,
            providers::CATALOG_TTL,
            refresh,
            true,
            || {
                providers::read_json(|| {
                    Ok(providers::http()?.get(&url).timeout(Duration::from_secs(10)))
                })
            },
        )?;
        parse_communities(&data)
    }

    pub(super) fn hexium_has_community(&self, slug: &str, refresh: bool) -> Result<bool, String> {
        if !valid_slug(slug) {
            return Ok(false);
        }
        Ok(self
            .hexium_communities(refresh)?
            .iter()
            .any(|c| c.identifier == slug))
    }

    /// Resolves a Hexium community slug for non-ECOSYSTEM games by normalized title.
    /// Games already managed via `community(game)` load Hexium inside `snapshot()`.
    pub fn hexium_game(
        &self,
        game: &LibraryGame,
        refresh: bool,
    ) -> Result<Option<String>, String> {
        if community(game).is_some() {
            return Ok(None);
        }
        let title = providers::normalized_title(&game.title);
        if title.is_empty() {
            return Ok(None);
        }
        let communities = self.hexium_communities(refresh)?;
        let mut matches = communities
            .into_iter()
            .filter(|c| providers::normalized_title(&c.name) == title);
        let first = matches.next().map(|c| c.identifier);
        Ok(first.filter(|id| matches.all(|c| &c.identifier == id)))
    }

    pub fn hexium_page(
        &self,
        slug: &str,
        query: &str,
        page: u32,
        order: CatalogOrder,
        refresh: bool,
    ) -> Result<CatalogPage, String> {
        let (index, _) = self.hexium_catalog(slug, refresh && page == 1)?;
        let needle = query.trim().to_lowercase();
        let mut packages = summarize(&index, slug, true);
        if !needle.is_empty() {
            packages.retain(|p| {
                p.name.to_lowercase().contains(&needle)
                    || p.owner.to_lowercase().contains(&needle)
                    || p.description.to_lowercase().contains(&needle)
                    || p.id.to_lowercase().contains(&needle)
            });
        }
        if order == CatalogOrder::Trending {
            let updated: HashMap<String, i64> = (0..index.len())
                .filter_map(|i| {
                    let pkg = index.get_package_at(i)?;
                    Some((pkg.full_name?, pkg.date_updated.unix_timestamp()))
                })
                .collect();
            packages.sort_by(|a, b| {
                let da = parse_id(&a.id).and_then(|(_, n)| updated.get(n));
                let db = parse_id(&b.id).and_then(|(_, n)| updated.get(n));
                db.cmp(&da).then_with(|| b.downloads.cmp(&a.downloads))
            });
        }
        let page = page.max(1);
        let start = usize::try_from(page - 1)
            .unwrap_or(usize::MAX)
            .saturating_mul(PAGE_SIZE);
        if start >= packages.len() {
            return Ok(CatalogPage::default());
        }
        let end = (start + PAGE_SIZE).min(packages.len());
        let next = (end < packages.len()).then_some(page + 1);
        Ok(CatalogPage {
            packages: packages[start..end].to_vec(),
            next,
            ..Default::default()
        })
    }

    pub(super) fn hexium_cache_path(&self, community: &str) -> PathBuf {
        self.cache.join("hexium").join(format!("{community}.json"))
    }

    fn hexium_raw_cache_path(&self, community: &str) -> PathBuf {
        self.cache
            .join("hexium")
            .join(format!("{community}-api.json"))
    }

    pub(super) fn cached_hexium_packages(
        &self,
        community: &str,
        refresh: bool,
    ) -> Option<Arc<Vec<Package>>> {
        let key = format!("hexium:{community}");
        if !refresh
            && let Some(catalog) = self
                .catalogs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&key)
            && catalog.updated.elapsed() < CATALOG_TTL
        {
            return Some(catalog.packages.clone());
        }
        let path = self.hexium_cache_path(community);
        let fresh = fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < CATALOG_TTL);
        if (!refresh && fresh) || crate::http::network_disabled() {
            let bytes = fs::read(&path).ok()?;
            let packages: Vec<Package> = serde_json::from_slice(&bytes).ok()?;
            return Some(Arc::new(packages));
        }
        None
    }

    pub(super) fn hexium_catalog(
        &self,
        community: &str,
        refresh: bool,
    ) -> Result<(Arc<PackageIndex>, Arc<Vec<Package>>), String> {
        if !valid_slug(community) {
            return Err("Invalid Hexium community identifier".into());
        }
        let key = format!("hexium:{community}");
        if !refresh
            && let Some(catalog) = self
                .catalogs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&key)
            && catalog.updated.elapsed() < CATALOG_TTL
        {
            return Ok((catalog.index.clone(), catalog.packages.clone()));
        }
        let raw_path = self.hexium_raw_cache_path(community);
        let read_raw = || -> Option<Vec<thunderstore_engine::models::Package>> {
            let bytes = fs::read(&raw_path).ok()?;
            serde_json::from_slice(&bytes).ok()
        };
        let fresh = fs::metadata(&raw_path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < CATALOG_TTL);
        let raw = if !refresh && fresh {
            match read_raw() {
                Some(raw) => raw,
                None => self.fetch_hexium_index(community, &raw_path)?,
            }
        } else if crate::http::network_disabled() {
            read_raw().ok_or_else(|| {
                "Mod networking is disabled in this diagnostic profile".to_owned()
            })?
        } else {
            match self.fetch_hexium_index(community, &raw_path) {
                Ok(raw) => raw,
                Err(error) => read_raw().ok_or(error)?,
            }
        };
        let index = Arc::new(PackageIndex::from(raw));
        let packages = Arc::new(summarize(&index, community, false));
        let _ = crate::storage::write_json(&self.hexium_cache_path(community), &*packages);
        self.catalogs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                key,
                Catalog {
                    updated: Instant::now(),
                    index: index.clone(),
                    packages: packages.clone(),
                },
            );
        Ok((index, packages))
    }

    fn fetch_hexium_index(
        &self,
        community: &str,
        raw_path: &Path,
    ) -> Result<Vec<thunderstore_engine::models::Package>, String> {
        let url = format!("{HOST}/c/{community}/api/v1/package/");
        let response = providers::http()?
            .get(&url)
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.to_string())?;
        let bytes = crate::util::read_limited(response, INDEX_LIMIT)
            .map_err(|e| e.to_string())?
            .ok_or("Hexium catalog response is too large")?;
        let raw: Vec<thunderstore_engine::models::Package> =
            serde_json::from_slice(&bytes).map_err(|e| format!("Invalid Hexium catalog: {e}"))?;
        if let Some(parent) = raw_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(raw_path, &bytes);
        Ok(raw)
    }

    pub(super) fn hexium_download_archive(
        &self,
        slug: &str,
        full_name: &str,
        cancelled: impl Fn() -> bool,
    ) -> Result<(InstalledMod, tempfile::NamedTempFile), String> {
        let (index, _) = self.hexium_catalog(slug, true)?;
        let package = index
            .get_package_by_full_name(full_name)
            .ok_or("This mod is no longer listed on Hexium")?;
        let version = package
            .latest_version()
            .ok_or("This Hexium mod has no downloadable version")?;
        let url = version
            .download_url
            .as_deref()
            .filter(|u| !u.is_empty())
            .ok_or("This Hexium mod has no download URL")?;
        let parsed = reqwest::Url::parse(url).map_err(|_| "Invalid Hexium download URL")?;
        if parsed.scheme() != "https" {
            return Err("Hexium downloads require HTTPS".into());
        }
        if crate::http::network_disabled() {
            return Err("Mod networking is disabled".into());
        }
        let mut response = providers::http()?
            .get(url)
            .timeout(Duration::from_secs(300))
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|e| format!("Hexium download failed: {e}"))?;
        if response.url().scheme() != "https" {
            return Err("Hexium download redirected away from HTTPS".into());
        }
        const MAX: u64 = 1024 * 1024 * 1024;
        if response.content_length().is_some_and(|bytes| bytes > MAX) {
            return Err("Hexium archive exceeds 1 GiB".into());
        }
        use std::io::{Read, Write};
        let mut archive = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
        let mut buffer = [0; 64 * 1024];
        let mut total = 0;
        loop {
            if cancelled() {
                return Err("Mod installation cancelled".into());
            }
            let bytes = response.read(&mut buffer).map_err(|e| e.to_string())?;
            if bytes == 0 {
                break;
            }
            total += bytes as u64;
            if total > MAX {
                return Err("Hexium archive exceeds 1 GiB".into());
            }
            archive
                .write_all(&buffer[..bytes])
                .map_err(|e| e.to_string())?;
        }
        if total == 0 {
            return Err("Hexium returned an empty archive".into());
        }
        let owner = full_name.split_once('-').map_or("", |(o, _)| o);
        let installed = InstalledMod {
            id: format!("hexium:{slug}:{full_name}"),
            name: package.name.clone().unwrap_or_else(|| full_name.into()),
            owner: owner.into(),
            version: version.version_number.clone().unwrap_or_default(),
            enabled: true,
            local: false,
            dependencies: Vec::new(),
            automatic: false,
            hexium: true,
        };
        Ok((installed, archive))
    }

    pub(super) fn hexium_details(
        &self,
        game: &LibraryGame,
        id: &str,
    ) -> Result<crate::details::Details, String> {
        let (explicit_slug, full_name) =
            parse_id(id).ok_or_else(|| "Invalid Hexium mod identifier".to_owned())?;
        let slug = match explicit_slug {
            Some(slug) => slug,
            None => community(game).ok_or("Hexium does not list this game")?,
        };
        let (index, _) = self.hexium_catalog(slug, false)?;
        let package = index
            .get_package_by_full_name(full_name)
            .ok_or("This mod is no longer listed on Hexium")?;
        let page = package
            .package_url
            .clone()
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| page_url(slug, full_name));
        let qualify = explicit_slug.is_some();
        let (details, compatibility) = std::thread::scope(|scope| {
            let compat = scope.spawn(|| {
                self.hexium_compatibility(slug, qualify, &page, &index, &package)
            });
            let details = self.thunderstore_like_details(
                game,
                slug,
                id,
                full_name,
                HOST,
                page.clone(),
                &package,
                Some(&index),
            );
            (details, compat.join().unwrap_or_default())
        });
        let mut details = details?;
        if !compatibility.is_empty()
            && let Some(meta) = details.mod_metadata.as_mut()
        {
            meta.compatibility = compatibility;
        }
        Ok(details)
    }

    fn hexium_compatibility(
        &self,
        slug: &str,
        qualify_community: bool,
        page: &str,
        index: &PackageIndex,
        package: &thunderstore_engine::models::Package,
    ) -> Vec<ModCompatibilityGroup> {
        if is_hexium_page_url(page)
            && let Ok(Value::String(html)) = self.provider_json_inner(page, false, true, || {
                providers::html(page).map(Value::String)
            })
        {
            let mut groups = parse_compatibility(&html, page, slug, qualify_community);
            fill_index_covers(&mut groups, index);
            return groups;
        }
        fallback_compatibility(slug, qualify_community, index, package)
    }
}

fn fill_index_covers(groups: &mut [ModCompatibilityGroup], index: &PackageIndex) {
    for group in groups {
        for item in &mut group.items {
            if item.cover.is_some() {
                continue;
            }
            let Some(mod_id) = item.mod_id.as_deref() else {
                continue;
            };
            let full_name = mod_id
                .strip_prefix("hexium:")
                .map(|rest| rest.split_once(':').map_or(rest, |(_, name)| name))
                .unwrap_or(mod_id);
            item.cover = index
                .get_package_by_full_name(full_name)
                .and_then(|pkg| pkg.latest_version().and_then(|ver| ver.icon.clone()))
                .filter(|url| safe_url(url));
        }
    }
}

fn selector(value: &str) -> Selector {
    Selector::parse(value).expect("valid Hexium selector")
}

fn is_hexium_page_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    parsed.scheme() == "https"
        && parsed
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case("hexium.gg") || host.to_ascii_lowercase().ends_with(".hexium.gg"))
}

fn normalized_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn element_text(element: ElementRef<'_>) -> String {
    normalized_text(&element.text().collect::<String>())
}

fn heading_text(heading: ElementRef<'_>) -> String {
    let mut parts = Vec::new();
    for child in heading.children() {
        match child.value() {
            Node::Text(text) => parts.push(text.text.to_string()),
            Node::Element(el) => {
                if el.classes().any(|c| c == "rr-count") {
                    continue;
                }
                if let Some(child_ref) = ElementRef::wrap(child) {
                    let inner = element_text(child_ref);
                    if !inner.is_empty() {
                        parts.push(inner);
                    }
                }
            }
            _ => {}
        }
    }
    normalized_text(&parts.join(" "))
}

fn looks_like_version(segment: &str) -> bool {
    segment.chars().next().is_some_and(|c| c.is_ascii_digit())
        && segment.contains('.')
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
}

fn hexium_mod_id_from_url(url: &str, slug: &str, qualify_community: bool) -> Option<String> {
    if !is_hexium_page_url(url) {
        return None;
    }
    let parsed = reqwest::Url::parse(url).ok()?;
    let segments: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
    if segments.len() == 3 && segments[0] == "mods" {
        let full_name = format!("{}-{}", segments[1], segments[2]);
        Some(if qualify_community {
            format!("hexium:{slug}:{full_name}")
        } else {
            format!("hexium:{full_name}")
        })
    } else {
        None
    }
}

fn parse_compatibility(
    html: &str,
    page: &str,
    slug: &str,
    qualify_community: bool,
) -> Vec<ModCompatibilityGroup> {
    let doc = Html::parse_document(html);
    let group_sel = selector("#fn-compat details.rr-group");
    let heading_sel = selector("summary .rr-h");
    let row_sel = selector("li.rr-row");
    let link_sel = selector(".rr-name a");
    let name_sel = selector(".rr-name");
    let meta_sel = selector(".rr-meta");
    let base_url = reqwest::Url::parse(page).ok();

    let mut groups = Vec::new();
    for group in doc.select(&group_sel) {
        let kind = if group.value().classes().any(|c| c == "rr-group--required") {
            ModCompatibilityKind::Required
        } else if group.value().classes().any(|c| c == "rr-group--optional") {
            ModCompatibilityKind::Optional
        } else if group.value().classes().any(|c| c == "rr-group--conflict") {
            ModCompatibilityKind::Conflict
        } else {
            ModCompatibilityKind::Other
        };
        let mut title = group
            .select(&heading_sel)
            .next()
            .map(heading_text)
            .unwrap_or_default();
        if title.is_empty() {
            title = match kind {
                ModCompatibilityKind::Required => "Required",
                ModCompatibilityKind::Optional => "Pairs well with",
                ModCompatibilityKind::Conflict => "Incompatible with",
                ModCompatibilityKind::Other => "Related",
            }
            .into();
        }

        let mut items = Vec::new();
        for row in group.select(&row_sel) {
            let (raw_name, url, mut mod_id) = if let Some(link) = row.select(&link_sel).next() {
                let raw_name = element_text(link);
                let url = link
                    .value()
                    .attr("href")
                    .and_then(|href| {
                        base_url
                            .as_ref()
                            .and_then(|base| base.join(href).ok())
                            .map(|u| u.to_string())
                            .or_else(|| Some(href.to_owned()))
                    })
                    .filter(|u| safe_url(u));
                let mod_id = url
                    .as_deref()
                    .and_then(|u| hexium_mod_id_from_url(u, slug, qualify_community));
                (raw_name, url, mod_id)
            } else if let Some(name_el) = row.select(&name_sel).next() {
                (element_text(name_el), None, None)
            } else {
                continue;
            };
            if raw_name.is_empty() {
                continue;
            }
            let display_name = if url.is_some() || !raw_name.contains('.') {
                raw_name.replace('_', " ")
            } else {
                raw_name.clone()
            };

            let mut author = String::new();
            let mut version = String::new();
            let mut notes_parts = Vec::new();
            if let Some(meta) = row.select(&meta_sel).next() {
                let meta_text = meta.text().collect::<String>();
                for part in meta_text.split('·').map(normalized_text) {
                    if part.is_empty() {
                        continue;
                    }
                    if part.to_ascii_lowercase().starts_with("not on ") {
                        continue;
                    } else if !author.is_empty() && version.is_empty() && looks_like_version(&part)
                    {
                        version = part;
                    } else if author.is_empty() && !looks_like_version(&part) {
                        author = part;
                    } else if version.is_empty() && looks_like_version(&part) {
                        version = part;
                    } else {
                        notes_parts.push(part);
                    }
                }
            }
            if mod_id.is_none()
                && !qualify_community
                && !author.is_empty()
                && !raw_name.contains('.')
                && !raw_name.contains(char::is_whitespace)
                && !author.contains(char::is_whitespace)
            {
                mod_id = Some(format!("{author}-{raw_name}"));
            }

            items.push(ModCompatibilityItem {
                name: display_name,
                author,
                version,
                notes: notes_parts.join(" · "),
                url,
                mod_id,
                cover: None,
            });
        }
        if !items.is_empty() {
            groups.push(ModCompatibilityGroup {
                kind,
                title,
                items,
            });
        }
    }
    groups
}

fn fallback_compatibility(
    slug: &str,
    qualify_community: bool,
    index: &PackageIndex,
    package: &thunderstore_engine::models::Package,
) -> Vec<ModCompatibilityGroup> {
    let Some(version) = package.latest_version() else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for dep in &version.dependencies {
        let Some((owner, rest)) = dep.split_once('-') else {
            continue;
        };
        let Some((name, dep_ver)) = rest.split_once('-') else {
            continue;
        };
        if slug == "valheim" && name.eq_ignore_ascii_case("BepInExPack_Valheim") {
            continue;
        }
        let full_name = format!("{owner}-{name}");
        let listed = index.get_package_by_full_name(&full_name);
        let url = listed.as_ref().map(|pkg| {
            pkg.package_url
                .clone()
                .filter(|u| !u.is_empty())
                .unwrap_or_else(|| page_url(slug, &full_name))
        });
        let mod_id = if listed.is_some() {
            Some(if qualify_community {
                format!("hexium:{slug}:{full_name}")
            } else {
                format!("hexium:{full_name}")
            })
        } else {
            (!qualify_community).then(|| full_name.clone())
        };
        let cover = listed
            .as_ref()
            .and_then(|pkg| pkg.latest_version())
            .and_then(|ver| ver.icon.clone())
            .filter(|url| safe_url(url));
        items.push(ModCompatibilityItem {
            name: name.replace('_', " "),
            author: owner.into(),
            version: dep_ver.into(),
            notes: String::new(),
            url,
            mod_id,
            cover,
        });
    }
    if items.is_empty() {
        return Vec::new();
    }
    vec![ModCompatibilityGroup {
        kind: ModCompatibilityKind::Required,
        title: "Required".into(),
        items,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_package(full_name: &str, version: &str, download_url: &str) -> thunderstore_engine::models::Package {
        let (owner, name) = full_name.split_once('-').unwrap();
        serde_json::from_value(serde_json::json!({
            "name": name,
            "full_name": full_name,
            "owner": owner,
            "package_url": format!("https://valheim.hexium.gg/mods/{owner}/{name}"),
            "date_created": "2026-12-01T00:00:00Z",
            "date_updated": "2026-12-02T00:00:00Z",
            "uuid4": "00000000-0000-0000-0000-000000000001",
            "rating_score": 5,
            "is_pinned": false,
            "is_deprecated": false,
            "has_nsfw_content": false,
            "categories": ["Mods"],
            "versions": [{
                "name": name,
                "full_name": format!("{full_name}-{version}"),
                "description": "Test package",
                "icon": "https://cdn.hexium.gg/icon.png",
                "version_number": version,
                "dependencies": [],
                "download_url": download_url,
                "downloads": 42,
                "date_created": "2026-12-02T00:00:00Z",
                "website_url": "",
                "is_active": true,
                "uuid4": "00000000-0000-0000-0000-000000000002",
                "file_size": 1024
            }]
        }))
        .expect("valid package json")
    }

    #[test]
    fn parses_managed_and_discovery_hexium_ids() {
        assert_eq!(parse_id("hexium:Azumatt-Crafty"), Some((None, "Azumatt-Crafty")));
        assert_eq!(
            parse_id("hexium:kenshi:Author-Mod"),
            Some((Some("kenshi"), "Author-Mod"))
        );
        assert_eq!(canonical_id("hexium:Azumatt-Crafty"), "Azumatt-Crafty");
        assert_eq!(canonical_id("Azumatt-Crafty"), "Azumatt-Crafty");
        assert!(is_managed_id("hexium:Azumatt-Crafty"));
        assert!(!is_managed_id("hexium:kenshi:Author-Mod"));
        assert_eq!(parse_id("hexium:"), None);
        assert_eq!(parse_id("hexium:a:b:c"), None);
        assert_eq!(parse_id("nexus:123"), None);
    }

    #[test]
    fn merge_indexes_prefers_primary_and_fills_missing_dependencies_from_fallback() {
        let hexium = PackageIndex::from(vec![
            sample_package("Azumatt-Mod", "2.0.0", "https://cdn.hexium.gg/a.zip"),
            sample_package("Shared-Lib", "1.1.0", "https://cdn.hexium.gg/shared.zip"),
        ]);
        let thunderstore = PackageIndex::from(vec![
            sample_package("Shared-Lib", "1.0.0", "https://gcdn.thunderstore.io/shared.zip"),
            sample_package("TSOnly-Dep", "1.0.0", "https://gcdn.thunderstore.io/dep.zip"),
        ]);
        let merged = merge_indexes(&hexium, &thunderstore);
        assert_eq!(merged.len(), 3);
        let shared = merged.get_package_by_full_name("Shared-Lib").unwrap();
        assert_eq!(
            shared.latest_version().unwrap().download_url.as_deref(),
            Some("https://cdn.hexium.gg/shared.zip")
        );
        let dep = merged.get_package_by_full_name("TSOnly-Dep").unwrap();
        assert_eq!(
            dep.latest_version().unwrap().download_url.as_deref(),
            Some("https://gcdn.thunderstore.io/dep.zip")
        );
    }

    #[test]
    fn merge_for_sources_respects_per_mod_origin() {
        let ts = PackageIndex::from(vec![
            sample_package("Owner-FromTS", "1.0.0", "https://gcdn.thunderstore.io/ts.zip"),
            sample_package("Owner-FromHX", "1.0.0", "https://gcdn.thunderstore.io/hx-old.zip"),
        ]);
        let hx = PackageIndex::from(vec![
            sample_package("Owner-FromTS", "1.0.1", "https://cdn.hexium.gg/ts-alt.zip"),
            sample_package("Owner-FromHX", "2.0.0", "https://cdn.hexium.gg/hx-new.zip"),
            sample_package("Owner-HexiumOnly", "1.0.0", "https://cdn.hexium.gg/only.zip"),
        ]);
        let hexium_mods = std::collections::BTreeSet::from(["Owner-FromHX".to_owned()]);
        let merged = merge_for_sources(&hexium_mods, Some(&ts), Some(&hx)).unwrap();
        assert_eq!(
            merged
                .get_package_by_full_name("Owner-FromTS")
                .unwrap()
                .latest_version()
                .unwrap()
                .download_url
                .as_deref(),
            Some("https://gcdn.thunderstore.io/ts.zip")
        );
        assert_eq!(
            merged
                .get_package_by_full_name("Owner-FromHX")
                .unwrap()
                .latest_version()
                .unwrap()
                .download_url
                .as_deref(),
            Some("https://cdn.hexium.gg/hx-new.zip")
        );
        assert!(merged.get_package_by_full_name("Owner-HexiumOnly").is_some());
    }

    #[test]
    fn parses_hexium_community_list_and_matches_normalized_title() {
        let data = serde_json::json!({
            "next": null,
            "previous": null,
            "results": [
                {"identifier": "kenshi", "name": "Kenshi"},
                {"identifier": "sfoy", "name": "Survival: Fountain of Youth"},
                {"identifier": "valheim", "name": "Valheim"}
            ]
        });
        let comms = parse_communities(&data).unwrap();
        assert_eq!(comms.len(), 3);
        assert_eq!(comms[0].identifier, "kenshi");
        assert_eq!(comms[1].identifier, "sfoy");
    }

    #[test]
    fn parses_hexium_compatibility_groups_and_items() {
        let html = r#"
            <section id="fn-compat" class="op-section">
                <h2 class="op-h">Compatibility</h2>
                <div class="modl-card">
                    <details class="rr-group rr-group--required">
                        <summary class="rr-sum">
                            <h3 class="rr-h">Required <span class="rr-count">2</span></h3>
                            <span class="rr-note">Install these too — Gale pulls them in for you.</span>
                        </summary>
                        <ul class="rr-rows">
                            <li class="rr-row">
                                <span class="rr-text">
                                    <span class="rr-name"><a href="/mods/ValheimModding/Jotunn">Jotunn</a></span>
                                    <span class="rr-meta">ValheimModding <span class="rr-sep">·</span>2.30.2</span>
                                </span>
                            </li>
                            <li class="rr-row">
                                <span class="rr-text">
                                    <span class="rr-name"><span class="mod-related-unlinked">REPOLib</span></span>
                                    <span class="rr-meta">Zehs <span class="rr-sep">·</span>4.4.0 <span class="rr-sep">·</span>Not on Hexium</span>
                                </span>
                            </li>
                        </ul>
                    </details>
                    <details class="rr-group rr-group--optional">
                        <summary class="rr-sum">
                            <h3 class="rr-h">Pairs well with <span class="rr-count">1</span></h3>
                            <span class="rr-note">Not required, but they work well together.</span>
                        </summary>
                        <ul class="rr-rows">
                            <li class="rr-row">
                                <span class="rr-text">
                                    <span class="rr-name"><a href="/mods/Dreanegade/Artisan_Mastery">Artisan_Mastery</a></span>
                                    <span class="rr-meta">Dreanegade <span class="rr-sep">·</span>1.1.2</span>
                                </span>
                            </li>
                        </ul>
                    </details>
                    <details class="rr-group rr-group--conflict">
                        <summary class="rr-sum">
                            <h3 class="rr-h">Incompatible with <span class="rr-count">2</span></h3>
                            <span class="rr-note">Do not run these in the same profile.</span>
                        </summary>
                        <ul class="rr-rows">
                            <li class="rr-row">
                                <span class="rr-text">
                                    <span class="rr-name"><span class="mod-related-unlinked">aedenthorn.CraftFromContainers</span></span>
                                    <span class="rr-meta"><span class="rr-sep">·</span>Not on Hexium</span>
                                </span>
                            </li>
                            <li class="rr-row">
                                <span class="rr-text">
                                    <span class="rr-name"><a href="/mods/HauseMeister/Craft_From_Containers_Redux">Craft_From_Containers_Redux</a></span>
                                    <span class="rr-meta">HauseMeister</span>
                                </span>
                            </li>
                        </ul>
                    </details>
                </div>
            </section>
        "#;
        let groups = parse_compatibility(
            html,
            "https://valheim.hexium.gg/mods/Azumatt/AzuCraftyBoxes",
            "valheim",
            false,
        );
        assert_eq!(groups.len(), 3);

        assert_eq!(groups[0].kind, ModCompatibilityKind::Required);
        assert_eq!(groups[0].title, "Required");
        assert_eq!(groups[0].items.len(), 2);
        assert_eq!(groups[0].items[0].name, "Jotunn");
        assert_eq!(groups[0].items[0].author, "ValheimModding");
        assert_eq!(groups[0].items[0].version, "2.30.2");
        assert_eq!(
            groups[0].items[0].url.as_deref(),
            Some("https://valheim.hexium.gg/mods/ValheimModding/Jotunn")
        );
        assert_eq!(
            groups[0].items[0].mod_id.as_deref(),
            Some("hexium:ValheimModding-Jotunn")
        );
        assert_eq!(groups[0].items[1].name, "REPOLib");
        assert_eq!(groups[0].items[1].author, "Zehs");
        assert_eq!(groups[0].items[1].version, "4.4.0");
        assert_eq!(groups[0].items[1].notes, "");
        assert_eq!(groups[0].items[1].url, None);
        assert_eq!(groups[0].items[1].mod_id.as_deref(), Some("Zehs-REPOLib"));

        assert_eq!(groups[1].kind, ModCompatibilityKind::Optional);
        assert_eq!(groups[1].title, "Pairs well with");
        assert_eq!(groups[1].items[0].name, "Artisan Mastery");
        assert_eq!(
            groups[1].items[0].mod_id.as_deref(),
            Some("hexium:Dreanegade-Artisan_Mastery")
        );

        assert_eq!(groups[2].kind, ModCompatibilityKind::Conflict);
        assert_eq!(groups[2].title, "Incompatible with");
        assert_eq!(groups[2].items[0].name, "aedenthorn.CraftFromContainers");
        assert_eq!(groups[2].items[0].author, "");
        assert_eq!(groups[2].items[0].notes, "");
        assert_eq!(groups[2].items[0].mod_id, None);
        assert_eq!(groups[2].items[1].name, "Craft From Containers Redux");
        assert_eq!(groups[2].items[1].author, "HauseMeister");
        assert_eq!(groups[2].items[1].version, "");
        assert_eq!(
            groups[2].items[1].mod_id.as_deref(),
            Some("hexium:HauseMeister-Craft_From_Containers_Redux")
        );

        let discovery_groups = parse_compatibility(
            html,
            "https://kenshi.hexium.gg/mods/Author/Mod",
            "kenshi",
            true,
        );
        assert_eq!(
            discovery_groups[0].items[0].mod_id.as_deref(),
            Some("hexium:kenshi:ValheimModding-Jotunn")
        );
        assert_eq!(discovery_groups[0].items[1].mod_id, None);
    }

    #[test]
    fn fallback_compatibility_builds_required_group_and_skips_assumed_bepinex() {
        let mut pkg = sample_package("Author-Mod", "1.0.0", "https://cdn.hexium.gg/a.zip");
        pkg.versions[0].dependencies = vec![
            "denikson-BepInExPack_Valheim-5.4.2360".into(),
            "ValheimModding-Jotunn-2.30.2".into(),
            "External-Lib-0.5.0".into(),
        ];
        let dep = sample_package("ValheimModding-Jotunn", "2.30.2", "https://cdn.hexium.gg/j.zip");
        let index = PackageIndex::from(vec![pkg.clone(), dep]);
        let groups = fallback_compatibility("valheim", false, &index, &pkg);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].kind, ModCompatibilityKind::Required);
        assert_eq!(groups[0].items.len(), 2);
        assert_eq!(groups[0].items[0].name, "Jotunn");
        assert_eq!(
            groups[0].items[0].mod_id.as_deref(),
            Some("hexium:ValheimModding-Jotunn")
        );
        assert_eq!(groups[0].items[0].notes, "");
        assert_eq!(groups[0].items[1].name, "Lib");
        assert_eq!(groups[0].items[1].notes, "");
        assert_eq!(groups[0].items[1].mod_id.as_deref(), Some("External-Lib"));
    }
}
