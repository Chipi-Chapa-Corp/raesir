use crate::{
    catalog,
    ferestre::{self, PackageSupport},
    http,
    model::{FerestreState, LibraryGame, Os, Report},
    protondb::{self, SteamEdition, Tier},
    providers::{ProviderId, ProviderStatus},
    util,
};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    sync::{LazyLock, Mutex},
    time::Duration,
};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const RESPONSE_LIMIT: u64 = 8 * 1024 * 1024;
const PER_STORE_LIMIT: usize = 16;
const DISCOUNTS_PER_STORE_LIMIT: usize = 36;
const GENRE_CACHE_TTL_SECS: u64 = 7 * 24 * 60 * 60;

static UBISOFT_ALGOLIA: LazyLock<Mutex<Option<(String, String)>>> =
    LazyLock::new(|| Mutex::new(None));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EligibilityVerdict {
    Eligible,
    AlreadyOwned,
    IncludedInGamePass,
    Caution,
    Incompatible,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseEligibility {
    pub verdict: EligibilityVerdict,
    pub headline: String,
    pub detail: String,
    pub can_purchase: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorePrice {
    pub formatted: String,
    pub original: Option<String>,
    pub discount_percent: Option<u8>,
    pub is_free: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoreItem {
    pub game: LibraryGame,
    pub price: Option<StorePrice>,
    pub coming_soon: bool,
    pub windows_supported: bool,
    pub linux_native: bool,
    pub owned_on_store: bool,
    #[serde(default)]
    pub wishlisted: bool,
    pub eligibility: PurchaseEligibility,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epic_namespace: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoreListing {
    pub primary: LibraryGame,
    pub offers: Vec<StoreItem>,
}

impl StoreListing {
    pub fn is_wishlisted(&self) -> bool {
        self.offers.iter().any(|o| o.wishlisted)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SearchResponse {
    pub query: String,
    pub listings: Vec<StoreListing>,
    pub warnings: Vec<String>,
}

struct RawCandidate {
    game: LibraryGame,
    price: Option<StorePrice>,
    coming_soon: bool,
    windows_supported: bool,
    linux_native: bool,
    epic_namespace: Option<String>,
    popularity: Option<u64>,
    store_rank: usize,
    genres: Vec<String>,
}

struct EligibilityContext<'a> {
    host_os: Os,
    owned_by_key: HashMap<(String, String), String>,
    owned_by_title: HashMap<String, String>,
    game_pass_ids: HashSet<String>,
    game_pass_titles: HashSet<String>,
    detected_providers: HashSet<ProviderId>,
    proton_ratings: HashMap<u32, Tier>,
    xbox_steam_editions: HashMap<String, SteamEdition>,
    _phantom: std::marker::PhantomData<&'a ()>,
}

impl<'a> EligibilityContext<'a> {
    fn build(
        host_os: Os,
        report: Option<&'a Report>,
        providers: &[ProviderStatus],
        cache_dir: &Path,
    ) -> Self {
        let mut owned_by_key = HashMap::new();
        let mut owned_by_title = HashMap::new();
        let mut game_pass_ids = HashSet::new();
        let mut game_pass_titles = HashSet::new();
        if let Some(report) = report {
            for game in &report.catalog {
                if game.game_pass && !game.xbox_console_only {
                    game_pass_ids.insert(game.id.to_ascii_uppercase());
                    let key = catalog::title_key(&game.title);
                    if !key.is_empty() {
                        game_pass_titles.insert(key);
                    }
                }
                if game.in_library && !game.game_pass_only {
                    let store_label = store_display_name(&game.store).to_owned();
                    owned_by_key.insert(
                        (game.store.clone(), game.id.to_ascii_uppercase()),
                        store_label.clone(),
                    );
                    let key = catalog::title_key(&game.title);
                    if !key.is_empty() {
                        owned_by_title.entry(key).or_insert(store_label);
                    }
                }
            }
        }
        let detected_providers = providers
            .iter()
            .filter(|status| status.detected)
            .map(|status| status.id)
            .collect();
        let proton_ratings = if host_os == Os::Linux {
            protondb::cached_ratings(cache_dir)
        } else {
            HashMap::new()
        };
        let xbox_steam_editions = if host_os == Os::Linux {
            protondb::cached_xbox_editions(cache_dir, &proton_ratings)
        } else {
            HashMap::new()
        };
        Self {
            host_os,
            owned_by_key,
            owned_by_title,
            game_pass_ids,
            game_pass_titles,
            detected_providers,
            proton_ratings,
            xbox_steam_editions,
            _phantom: std::marker::PhantomData,
        }
    }
}

pub fn store_display_name(store: &str) -> &'static str {
    match store {
        "steam" => "Steam",
        "epic" => "Epic Games",
        "epic_v2" => "Epic Games v2",
        "ea" => "EA",
        "ubisoft" => "Ubisoft Connect",
        "xbox" => "Xbox",
        "wargaming" => "Wargaming",
        "sideload" => "Sideloaded",
        "emulated" => "Emulated",
        _ => "Store",
    }
}

pub fn search(
    query: &str,
    stores: &[String],
    host_os: Os,
    report: Option<&Report>,
    providers: &[ProviderStatus],
    cache_dir: &Path,
) -> SearchResponse {
    search_with_mode(query, stores, host_os, report, providers, cache_dir, false)
}

pub fn search_discounts(
    query: &str,
    stores: &[String],
    host_os: Os,
    report: Option<&Report>,
    providers: &[ProviderStatus],
    cache_dir: &Path,
) -> SearchResponse {
    search_with_mode(query, stores, host_os, report, providers, cache_dir, true)
}

fn search_with_mode(
    query: &str,
    stores: &[String],
    host_os: Os,
    report: Option<&Report>,
    providers: &[ProviderStatus],
    cache_dir: &Path,
    discounts_only: bool,
) -> SearchResponse {
    let trimmed = query.trim();
    if stores.is_empty() {
        return SearchResponse {
            query: trimmed.to_owned(),
            listings: Vec::new(),
            warnings: Vec::new(),
        };
    }

    let targets = deduplicate_store_targets(stores);
    let mut all_candidates = Vec::new();
    let mut warnings = Vec::new();
    let mut genre_minutes: HashMap<String, u64> = HashMap::new();

    if http::network_disabled() {
        if !discounts_only {
            for store in &targets {
                if store == "wargaming" {
                    all_candidates.extend(search_wargaming(trimmed));
                } else if store == "xbox" {
                    all_candidates.extend(search_xbox_cached(trimmed, report));
                }
            }
        }
    } else if let Ok(client) = http::client() {
        let steam_tags = discounts_only.then(|| load_steam_tag_map(client, cache_dir));
        let tag_map_ref = steam_tags.as_ref();
        let (per_store, computed_genres) = std::thread::scope(|scope| {
            let genre_handle = discounts_only.then(|| {
                scope.spawn(move || {
                    user_genre_minutes(client, report, cache_dir, tag_map_ref.unwrap())
                })
            });
            let handles: Vec<_> = targets
                .iter()
                .map(|store| {
                    let store = store.clone();
                    scope.spawn(move || {
                        let res = if discounts_only {
                            match store.as_str() {
                                "steam" => {
                                    search_steam_discounts(client, trimmed, tag_map_ref.unwrap())
                                }
                                "xbox" => search_xbox_discounts(client, trimmed, report),
                                "epic" | "epic_v2" => {
                                    search_epic_with_sale(client, trimmed, &store, true)
                                }
                                "ea" if !trimmed.is_empty() => search_ea(client, trimmed),
                                "ubisoft" if !trimmed.is_empty() => search_ubisoft(client, trimmed),
                                _ => Ok(Vec::new()),
                            }
                        } else {
                            match store.as_str() {
                                "steam" => search_steam(client, trimmed),
                                "xbox" => search_xbox(client, trimmed, report),
                                "epic" | "epic_v2" => {
                                    search_epic_with_sale(client, trimmed, &store, false)
                                }
                                "ea" => search_ea(client, trimmed),
                                "ubisoft" => search_ubisoft(client, trimmed),
                                "wargaming" => Ok(search_wargaming(trimmed)),
                                _ => Ok(Vec::new()),
                            }
                        };
                        (store, res)
                    })
                })
                .collect();
            let stores_out: Vec<(String, Result<Vec<RawCandidate>, String>)> = handles
                .into_iter()
                .filter_map(|handle| handle.join().ok())
                .collect();
            let genres_out = genre_handle
                .and_then(|h| h.join().ok())
                .unwrap_or_default();
            (stores_out, genres_out)
        });
        genre_minutes = computed_genres;

        for (store, result) in per_store {
            match result {
                Ok(items) => {
                    all_candidates.extend(items);
                }
                Err(error) => {
                    warnings.push(format!("{}: {error}", store_display_name(&store)));
                }
            }
        }
    }

    let steam_wishlist = crate::steam::wishlist::load_or_fetch(cache_dir, report);
    if discounts_only
        && !steam_wishlist.is_empty()
        && !http::network_disabled()
        && let Ok(client) = http::client()
    {
        let existing_steam: HashSet<u32> = all_candidates
            .iter()
            .filter(|c| c.game.store == "steam")
            .filter_map(|c| c.game.id.parse::<u32>().ok())
            .collect();
        let missing: Vec<u32> = steam_wishlist
            .iter()
            .copied()
            .filter(|id| !existing_steam.contains(id))
            .take(32)
            .collect();
        if !missing.is_empty() {
            all_candidates.extend(fetch_steam_wishlist_discounts(client, &missing, trimmed));
        }
    }

    if discounts_only {
        all_candidates.retain(|c| {
            c.price
                .as_ref()
                .and_then(|p| p.discount_percent)
                .is_some_and(|pct| pct > 0)
        });
    }

    let mut games_for_ferestre: Vec<LibraryGame> =
        all_candidates.iter().map(|c| c.game.clone()).collect();
    ferestre::mark_tested_games(host_os, &mut games_for_ferestre);
    for (candidate, updated) in all_candidates.iter_mut().zip(games_for_ferestre) {
        candidate.game.ferestre_test = updated.ferestre_test;
    }

    let context = EligibilityContext::build(host_os, report, providers, cache_dir);
    let mut items = Vec::with_capacity(all_candidates.len());
    let mut signals: HashMap<(String, String), (Option<u64>, usize)> =
        HashMap::with_capacity(all_candidates.len());
    let mut candidate_genres: HashMap<(String, String), Vec<String>> = HashMap::new();
    for mut candidate in all_candidates {
        let candidate_popularity = candidate.popularity;
        let candidate_rank = candidate.store_rank;
        let genres = std::mem::take(&mut candidate.genres);
        if let Some(report) = report {
            merge_library_state(&mut candidate.game, report);
        }
        if candidate.game.store == "xbox"
            && context
                .game_pass_ids
                .contains(&candidate.game.id.to_ascii_uppercase())
        {
            candidate.game.game_pass = true;
        }
        let exact_key = (
            candidate.game.store.clone(),
            candidate.game.id.to_ascii_uppercase(),
        );
        if !genres.is_empty() {
            candidate_genres
                .entry(exact_key.clone())
                .or_default()
                .extend(genres);
        }
        signals
            .entry(exact_key.clone())
            .and_modify(|(pop, rank)| {
                if candidate_popularity.is_some()
                    && (*pop).is_none_or(|p| candidate_popularity > Some(p))
                {
                    *pop = candidate_popularity;
                }
                *rank = (*rank).min(candidate_rank);
            })
            .or_insert((candidate_popularity, candidate_rank));
        let owned_on_store = (candidate.game.in_library && !candidate.game.game_pass_only)
            || context.owned_by_key.contains_key(&exact_key);
        if candidate.game.client_os.is_empty()
            && ProviderId::from_id(&candidate.game.store)
                .is_some_and(|id| context.detected_providers.contains(&id))
            && host_os != Os::Unknown
        {
            candidate.game.client_os = vec![host_os];
        }
        let is_free = candidate.price.as_ref().is_some_and(|p| p.is_free);
        let eligibility = evaluate_eligibility(
            &candidate.game,
            candidate.coming_soon,
            candidate.windows_supported,
            candidate.linux_native,
            is_free,
            None,
            &context,
        );
        let wishlisted = candidate
            .game
            .metadata_steam_appid
            .or_else(|| {
                (candidate.game.store == "steam")
                    .then(|| candidate.game.id.parse::<u32>().ok())
                    .flatten()
            })
            .is_some_and(|id| steam_wishlist.contains(&id));
        items.push(StoreItem {
            game: candidate.game,
            price: candidate.price,
            coming_soon: candidate.coming_soon,
            windows_supported: candidate.windows_supported,
            linux_native: candidate.linux_native,
            owned_on_store,
            wishlisted,
            eligibility,
            epic_namespace: candidate.epic_namespace,
        });
    }

    if !discounts_only && let Some(report) = report {
        append_matching_owned_entries(&mut items, report, &context);
        if !http::network_disabled()
            && let Ok(client) = http::client()
        {
            enrich_steam_item_prices(client, &mut items);
        }
    }

    let mut listings = group_store_items(items, host_os);
    if discounts_only {
        listings.retain(|listing| {
            listing.offers.iter().any(|offer| {
                offer
                    .price
                    .as_ref()
                    .and_then(|p| p.discount_percent)
                    .is_some_and(|pct| pct > 0)
            })
        });
        rank_discount_listings(&mut listings, &candidate_genres, &genre_minutes, &signals);
    } else {
        rank_listings(&mut listings, &signals, trimmed);
    }

    SearchResponse {
        query: trimmed.to_owned(),
        listings,
        warnings,
    }
}

fn append_matching_owned_entries(
    items: &mut Vec<StoreItem>,
    report: &Report,
    context: &EligibilityContext<'_>,
) {
    let group_keys: HashSet<String> = items.iter().map(|i| store_group_key(&i.game)).collect();
    if group_keys.is_empty() {
        return;
    }
    let mut present: HashSet<(String, String)> = items
        .iter()
        .map(|i| (store_group_key(&i.game), i.game.store.clone()))
        .collect();
    for owned in &report.catalog {
        if !owned.in_library || owned.game_pass_only {
            continue;
        }
        let gkey = store_group_key(owned);
        if !group_keys.contains(&gkey) || !present.insert((gkey, owned.store.clone())) {
            continue;
        }
        let mut game = owned.clone();
        if game.store_page.is_none()
            && game.store == "xbox"
            && crate::xbox_store::product_id(&game.id)
        {
            game.store_page = Some(catalog::url(
                "Xbox",
                format!("https://www.xbox.com/games/store/_/{}", game.id),
            ));
        }
        let eligibility = evaluate_eligibility(
            &game,
            false,
            !game.xbox_console_only,
            false,
            false,
            None,
            context,
        );
        items.push(StoreItem {
            windows_supported: !game.xbox_console_only,
            game,
            price: None,
            coming_soon: false,
            linux_native: false,
            owned_on_store: true,
            wishlisted: false,
            eligibility,
            epic_namespace: None,
        });
    }
}

fn strip_group_title_suffixes(title: &str) -> &str {
    const SUFFIXES: &[&str] = &[
        "(pc)",
        "(windows)",
        "(windows 10)",
        "(win10)",
        "digital standard edition",
        "standard edition",
        "windows 10 edition",
        "windows edition",
        "pc edition",
        "for windows 10",
        "for windows",
        "base game",
        "windows 10",
        "windows",
        "pc",
    ];
    let mut current = title.trim();
    loop {
        let lower = current.to_ascii_lowercase();
        let mut stripped = None;
        for &suffix in SUFFIXES {
            if let Some(prefix) = lower.strip_suffix(suffix) {
                let boundary = prefix.is_empty()
                    || prefix
                        .chars()
                        .next_back()
                        .is_some_and(|c| !c.is_alphanumeric());
                if boundary {
                    let candidate = current[..prefix.len()].trim_end_matches(|c: char| {
                        c.is_whitespace() || matches!(c, '-' | '–' | '—' | ':' | '·' | '|' | '/')
                    });
                    if !candidate.is_empty() {
                        stripped = Some(candidate);
                        break;
                    }
                }
            }
        }
        match stripped {
            Some(next) if next.len() < current.len() => current = next,
            _ => return current,
        }
    }
}

pub fn store_group_key(game: &LibraryGame) -> String {
    let mut key = catalog::title_key(strip_group_title_suffixes(&game.title));
    for suffix in ["standardedition", "forwindows", "windowsedition", "pcedition"] {
        if let Some(stripped) = key.strip_suffix(suffix)
            && !stripped.is_empty()
        {
            key = stripped.to_owned();
            break;
        }
    }
    if key.is_empty() {
        game.key.clone()
    } else if game.is_demo {
        format!("{key}\0demo")
    } else {
        key
    }
}

fn store_order(store: &str) -> usize {
    match store {
        "steam" => 0,
        "epic" => 1,
        "epic_v2" => 2,
        "ea" => 3,
        "ubisoft" => 4,
        "xbox" => 5,
        "wargaming" => 6,
        _ => 7,
    }
}

fn installed_on_host(game: &LibraryGame, host_os: Os) -> bool {
    host_os != Os::Unknown
        && game
            .installations
            .iter()
            .any(|i| i.os == host_os && matches!(i.state.as_str(), "installed" | "external"))
}

fn group_store_items(items: Vec<StoreItem>, host_os: Os) -> Vec<StoreListing> {
    let mut groups: Vec<(String, Vec<StoreItem>)> = Vec::new();
    let mut index_by_key: HashMap<String, usize> = HashMap::new();

    for item in items {
        let key = store_group_key(&item.game);
        if let Some(&idx) = index_by_key.get(&key) {
            let offers = &mut groups[idx].1;
            if let Some(existing) = offers.iter_mut().find(|o| o.game.store == item.game.store) {
                if item.owned_on_store && !existing.owned_on_store {
                    *existing = item;
                }
            } else {
                offers.push(item);
            }
        } else {
            let idx = groups.len();
            index_by_key.insert(key.clone(), idx);
            groups.push((key, vec![item]));
        }
    }

    groups
        .into_iter()
        .map(|(_, mut offers)| {
            offers.sort_by_key(|o| {
                (
                    !installed_on_host(&o.game, host_os),
                    !o.owned_on_store,
                    store_order(&o.game.store),
                )
            });
            let primary_idx = offers
                .iter()
                .position(|o| installed_on_host(&o.game, host_os))
                .or_else(|| offers.iter().position(|o| o.owned_on_store))
                .or_else(|| offers.iter().position(|o| o.game.cover.is_some()))
                .unwrap_or(0);
            let mut primary = offers[primary_idx].game.clone();
            if primary.cover.is_none() {
                primary.cover = offers.iter().find_map(|o| o.game.cover.clone());
            }
            primary.game_pass = offers.iter().any(|o| o.game.game_pass);
            if primary.install.is_none()
                && let Some(donor) = offers.iter().find(|o| o.game.install.is_some())
            {
                primary.install = donor.game.install.clone();
            }
            StoreListing { primary, offers }
        })
        .collect()
}

pub fn refine_eligibility_with_proton(
    item: &StoreItem,
    host_os: Os,
    tier: Option<Tier>,
    report: Option<&Report>,
    providers: &[ProviderStatus],
    cache_dir: &Path,
) -> PurchaseEligibility {
    let context = EligibilityContext::build(host_os, report, providers, cache_dir);
    evaluate_eligibility(
        &item.game,
        item.coming_soon,
        item.windows_supported,
        item.linux_native,
        item.price.as_ref().is_some_and(|p| p.is_free),
        tier,
        &context,
    )
}

fn deduplicate_store_targets(stores: &[String]) -> Vec<String> {
    let mut targets = Vec::new();
    let has_epic = stores.iter().any(|s| s == "epic");
    let has_epic_v2 = stores.iter().any(|s| s == "epic_v2");
    for store in stores {
        if store == "epic" && has_epic && has_epic_v2 {
            continue;
        }
        if !targets.contains(store) {
            targets.push(store.clone());
        }
    }
    targets
}

fn merge_library_state(game: &mut LibraryGame, report: &Report) {
    let target_title = store_group_key(game);
    let Some(existing) = report
        .catalog
        .iter()
        .find(|entry| entry.store == game.store && entry.id.eq_ignore_ascii_case(&game.id))
        .or_else(|| {
            (!target_title.is_empty()).then(|| {
                report.catalog.iter().find(|entry| {
                    entry.store == game.store
                        && entry.in_library
                        && store_group_key(entry) == target_title
                })
            })?
        })
    else {
        return;
    };
    let store_cover = game.cover.clone();
    let store_page = game.store_page.clone();
    let store_game_pass = game.game_pass;
    let store_ferestre_test = game.ferestre_test.clone();
    *game = existing.clone();
    game.game_pass |= store_game_pass;
    if game.cover.is_none() {
        game.cover = store_cover;
    }
    if game.store_page.is_none() {
        game.store_page = store_page;
    }
    if game.ferestre_test.is_none() {
        game.ferestre_test = store_ferestre_test;
    }
}

fn evaluate_eligibility(
    game: &LibraryGame,
    coming_soon: bool,
    windows_supported: bool,
    linux_native: bool,
    is_free: bool,
    live_proton_tier: Option<Tier>,
    ctx: &EligibilityContext<'_>,
) -> PurchaseEligibility {
    let store_name = store_display_name(&game.store);
    let exact_key = (game.store.clone(), game.id.to_ascii_uppercase());
    if (game.in_library && !game.game_pass_only) || ctx.owned_by_key.contains_key(&exact_key) {
        return PurchaseEligibility {
            verdict: EligibilityVerdict::AlreadyOwned,
            headline: "Already in your library".into(),
            detail: format!("You already own this edition on {store_name}."),
            can_purchase: false,
        };
    }

    let normalized_title = catalog::title_key(&game.title);
    if !normalized_title.is_empty()
        && let Some(other_store) = ctx.owned_by_title.get(&normalized_title)
    {
        let detail = if is_free {
            format!(
                "You already own {} on {other_store}. Also free on {store_name}.",
                game.title
            )
        } else {
            format!(
                "You already own {} on {other_store}. Buying again on {store_name} is optional.",
                game.title
            )
        };
        return PurchaseEligibility {
            verdict: EligibilityVerdict::AlreadyOwned,
            headline: format!("Owned on {other_store}"),
            detail,
            can_purchase: false,
        };
    }

    if game.xbox_console_only {
        return PurchaseEligibility {
            verdict: EligibilityVerdict::Unavailable,
            headline: "Console only".into(),
            detail: "This Xbox Store edition only includes console packages and cannot run on PC."
                .into(),
            can_purchase: false,
        };
    }

    if !windows_supported && !linux_native {
        return PurchaseEligibility {
            verdict: EligibilityVerdict::Unavailable,
            headline: "Not available for PC".into(),
            detail: "This store listing does not include a Windows or Linux PC edition.".into(),
            can_purchase: false,
        };
    }

    if ctx.host_os == Os::Linux && game.store == "xbox" && game.ferestre_unsupported_package {
        return PurchaseEligibility {
            verdict: EligibilityVerdict::Incompatible,
            headline: "Not compatible with Linux".into(),
            detail: "This Xbox Store edition uses a package format Ferestre cannot install on Linux."
                .into(),
            can_purchase: false,
        };
    }

    if ctx.host_os == Os::Linux
        && game.store == "xbox"
        && let Some(test) = &game.ferestre_test
    {
        match test.state {
            FerestreState::Broken => {
                return PurchaseEligibility {
                    verdict: EligibilityVerdict::Incompatible,
                    headline: "Doesn't run on Linux".into(),
                    detail: "Ferestre compatibility testing marks this Xbox edition as broken on Linux."
                        .into(),
                    can_purchase: false,
                };
            }
            FerestreState::Menus => {
                return PurchaseEligibility {
                    verdict: EligibilityVerdict::Incompatible,
                    headline: "Menus only on Linux".into(),
                    detail: "Ferestre testing reports this Xbox edition only reaches menus on Linux."
                        .into(),
                    can_purchase: false,
                };
            }
            _ => {}
        }
    }

    if game.game_pass
        || (!normalized_title.is_empty() && ctx.game_pass_titles.contains(&normalized_title))
    {
        return PurchaseEligibility {
            verdict: EligibilityVerdict::IncludedInGamePass,
            headline: "Included with Game Pass".into(),
            detail: "Available in PC Game Pass. You can play via Game Pass or purchase to own permanently."
                .into(),
            can_purchase: true,
        };
    }

    if coming_soon {
        return PurchaseEligibility {
            verdict: EligibilityVerdict::Caution,
            headline: "Pre-order / Coming soon".into(),
            detail: "Not yet released. Compatibility and final requirements may change before launch."
                .into(),
            can_purchase: true,
        };
    }

    let provider_id = ProviderId::from_id(&game.store);
    let provider_detected = provider_id.is_some_and(|id| ctx.detected_providers.contains(&id));

    if ctx.host_os == Os::Windows {
        if !windows_supported {
            return PurchaseEligibility {
                verdict: EligibilityVerdict::Incompatible,
                headline: "Not supported on Windows".into(),
                detail: "This edition does not list Windows support.".into(),
                can_purchase: false,
            };
        }
        return if provider_detected {
            PurchaseEligibility {
                verdict: EligibilityVerdict::Eligible,
                headline: "Eligible for Windows".into(),
                detail: format!("Compatible with Windows and ready to manage with {store_name}."),
                can_purchase: true,
            }
        } else {
            PurchaseEligibility {
                verdict: EligibilityVerdict::Caution,
                headline: "Eligible · Client not detected".into(),
                detail: format!(
                    "Compatible with Windows. Install {store_name} in Providers to download after purchase."
                ),
                can_purchase: true,
            }
        };
    }

    if ctx.host_os == Os::Linux {
        match game.store.as_str() {
            "steam" => {
                let tier = live_proton_tier.or_else(|| {
                    game.id
                        .parse::<u32>()
                        .ok()
                        .and_then(|id| ctx.proton_ratings.get(&id).copied())
                });
                if linux_native || tier == Some(Tier::Native) {
                    return PurchaseEligibility {
                        verdict: EligibilityVerdict::Eligible,
                        headline: "Eligible · Native Linux".into(),
                        detail: "Runs natively on Linux via Steam.".into(),
                        can_purchase: true,
                    };
                }
                return match tier {
                    Some(Tier::Platinum) => PurchaseEligibility {
                        verdict: EligibilityVerdict::Eligible,
                        headline: "Eligible · ProtonDB Platinum".into(),
                        detail: "Runs out of the box on Linux with Steam Proton.".into(),
                        can_purchase: true,
                    },
                    Some(Tier::Gold) => PurchaseEligibility {
                        verdict: EligibilityVerdict::Eligible,
                        headline: "Eligible · ProtonDB Gold".into(),
                        detail: "Runs well on Linux with Steam Proton.".into(),
                        can_purchase: true,
                    },
                    Some(Tier::Silver) => PurchaseEligibility {
                        verdict: EligibilityVerdict::Caution,
                        headline: "Partial Linux support · Silver".into(),
                        detail: "Rated ProtonDB Silver. Playable on Linux with minor issues or tweaks."
                            .into(),
                        can_purchase: true,
                    },
                    Some(Tier::Bronze) => PurchaseEligibility {
                        verdict: EligibilityVerdict::Caution,
                        headline: "Partial Linux support · Bronze".into(),
                        detail: "Rated ProtonDB Bronze. Expect rough edges or manual tweaks on Linux."
                            .into(),
                        can_purchase: true,
                    },
                    Some(Tier::Borked) => PurchaseEligibility {
                        verdict: EligibilityVerdict::Incompatible,
                        headline: "Incompatible · ProtonDB Borked".into(),
                        detail: "Rated ProtonDB Borked and does not run reliably on Linux.".into(),
                        can_purchase: false,
                    },
                    Some(Tier::Native) => unreachable!(),
                    None => PurchaseEligibility {
                        verdict: EligibilityVerdict::Eligible,
                        headline: "Eligible · Windows via Proton".into(),
                        detail: "Steam PC edition. ProtonDB has no cached rating yet; check details before buying."
                            .into(),
                        can_purchase: true,
                    },
                };
            }
            "xbox" => {
                if let Some(test) = &game.ferestre_test {
                    match test.state {
                        FerestreState::Playable => {
                            return PurchaseEligibility {
                                verdict: EligibilityVerdict::Eligible,
                                headline: "Eligible · Verified on Linux".into(),
                                detail: "PC MSIXVC package verified playable on Linux via Ferestre."
                                    .into(),
                                can_purchase: true,
                            };
                        }
                        FerestreState::PlayableWithIssues => {
                            return PurchaseEligibility {
                                verdict: EligibilityVerdict::Caution,
                                headline: "Playable with issues on Linux".into(),
                                detail: "PC MSIXVC package runs on Linux via Ferestre with known issues."
                                    .into(),
                                can_purchase: true,
                            };
                        }
                        _ => {}
                    }
                }
                if let Some(edition) = ctx.xbox_steam_editions.get(&game.title).copied() {
                    match edition {
                        SteamEdition::Listed(Some(Tier::Borked)) => {
                            return PurchaseEligibility {
                                verdict: EligibilityVerdict::Incompatible,
                                headline: "Likely incompatible on Linux".into(),
                                detail: "Steam edition is Borked on ProtonDB and Xbox edition is untested."
                                    .into(),
                                can_purchase: false,
                            };
                        }
                        SteamEdition::Listed(Some(Tier::Native | Tier::Platinum | Tier::Gold)) => {
                            return PurchaseEligibility {
                                verdict: EligibilityVerdict::Caution,
                                headline: "Eligible · Untested Xbox PC build".into(),
                                detail: "Installable PC package (MSIXVC); Steam edition runs well on ProtonDB."
                                    .into(),
                                can_purchase: true,
                            };
                        }
                        _ => {}
                    }
                }
                return if game.ferestre_pc_package {
                    PurchaseEligibility {
                        verdict: EligibilityVerdict::Caution,
                        headline: "Eligible · Untested on Linux".into(),
                        detail: "Uses an installable PC package (MSIXVC) for Ferestre, but Linux playability is untested."
                            .into(),
                        can_purchase: true,
                    }
                } else {
                    PurchaseEligibility {
                        verdict: EligibilityVerdict::Caution,
                        headline: "Check Linux package support".into(),
                        detail: "Xbox Store package support on Linux could not be confirmed."
                            .into(),
                        can_purchase: true,
                    }
                };
            }
            "epic" | "epic_v2" => {
                if linux_native {
                    return PurchaseEligibility {
                        verdict: EligibilityVerdict::Eligible,
                        headline: "Eligible · Native Linux".into(),
                        detail: format!("Native Linux release available on {store_name}."),
                        can_purchase: true,
                    };
                }
                return if provider_detected {
                    PurchaseEligibility {
                        verdict: EligibilityVerdict::Eligible,
                        headline: "Eligible · Via Wine/Proton".into(),
                        detail: format!(
                            "Windows PC edition on {store_name}; playable on Linux through Wine/Proton."
                        ),
                        can_purchase: true,
                    }
                } else {
                    PurchaseEligibility {
                        verdict: EligibilityVerdict::Caution,
                        headline: "Eligible · Client not detected".into(),
                        detail: format!(
                            "Install {store_name} in Providers to download and launch on Linux."
                        ),
                        can_purchase: true,
                    }
                };
            }
            _ => {
                return PurchaseEligibility {
                    verdict: EligibilityVerdict::Caution,
                    headline: "Eligible · Windows client".into(),
                    detail: format!(
                        "{store_name} PC edition. Requires Wine/Proton compatibility setup on Linux."
                    ),
                    can_purchase: true,
                };
            }
        }
    }

    PurchaseEligibility {
        verdict: EligibilityVerdict::Eligible,
        headline: "Eligible to purchase".into(),
        detail: format!("Available on {store_name}."),
        can_purchase: true,
    }
}

fn matches_acronym(title: &str, q_key: &str) -> bool {
    if q_key.len() < 2 {
        return false;
    }
    let initials: String = title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter_map(|word| word.chars().next())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    initials.starts_with(q_key)
}

fn listing_rank_score(
    listing: &StoreListing,
    signals: &HashMap<(String, String), (Option<u64>, usize)>,
    query: &str,
) -> (i64, std::cmp::Reverse<usize>) {
    let mut best_rank = PER_STORE_LIMIT;
    let mut max_pop: Option<u64> = None;
    for offer in &listing.offers {
        let key = (offer.game.store.clone(), offer.game.id.to_ascii_uppercase());
        if let Some(&(pop, rank)) = signals.get(&key) {
            best_rank = best_rank.min(rank);
            if let Some(p) = pop {
                max_pop = Some(max_pop.map_or(p, |cur| cur.max(p)));
            }
        }
    }

    let all_coming_soon =
        !listing.offers.is_empty() && listing.offers.iter().all(|o| o.coming_soon);
    let pop_score = match max_pop {
        Some(0) => {
            if all_coming_soon {
                30.0
            } else {
                0.0
            }
        }
        Some(n) => ((n as f64) + 1.0).log10() * 22.0,
        None => (68.0 - (best_rank as f64) * 4.5).max(28.0),
    };
    let rank_score = (PER_STORE_LIMIT.saturating_sub(best_rank) as f64) * 2.5;
    let multi_store_score = (listing.offers.len().saturating_sub(1) as f64) * 18.0;

    let title_score = if query.is_empty() {
        0.0
    } else {
        let q_lower = query.to_lowercase();
        let q_key = catalog::title_key(query);
        let t_lower = listing.primary.title.to_lowercase();
        let t_key = catalog::title_key(&listing.primary.title);
        if t_lower == q_lower {
            25.0
        } else if !q_key.is_empty() && t_key == q_key {
            20.0
        } else if t_lower.starts_with(&q_lower)
            || (!q_key.is_empty() && t_key.starts_with(&q_key))
        {
            14.0
        } else if matches_acronym(&listing.primary.title, &q_key) {
            12.0
        } else if t_lower.contains(&q_lower) || (!q_key.is_empty() && t_key.contains(&q_key)) {
            6.0
        } else {
            0.0
        }
    };

    let total = ((pop_score + rank_score + multi_store_score + title_score) * 1000.0).round() as i64;
    (total, std::cmp::Reverse(best_rank))
}

fn rank_listings(
    listings: &mut [StoreListing],
    signals: &HashMap<(String, String), (Option<u64>, usize)>,
    query: &str,
) {
    listings.sort_by_key(|listing| std::cmp::Reverse(listing_rank_score(listing, signals, query)));
}

fn canonical_genre_keys(raw: &str) -> Vec<String> {
    let lower = raw.trim().to_ascii_lowercase();
    let mut out = Vec::new();
    let mut push = |key: &str| {
        if !out.iter().any(|existing| existing == key) {
            out.push(key.to_owned());
        }
    };
    match lower.as_str() {
        "action" | "beat 'em up" | "hack and slash" | "spectacle fighter"
        | "character action game" => push("action"),
        "action-adventure" | "action & adventure" => {
            push("action");
            push("adventure");
        }
        "adventure" | "point & click" | "visual novel" | "interactive fiction" | "exploration"
        | "narrative" => push("adventure"),
        "rpg" | "role playing" | "role-playing" | "jrpg" | "crpg" | "tactical rpg"
        | "turn-based rpg" | "souls-like" | "soulslike" | "dungeon crawler" => push("rpg"),
        "action rpg" => {
            push("action");
            push("rpg");
        }
        "strategy" | "rts" | "turn-based strategy" | "grand strategy" | "4x" | "tower defense"
        | "city builder" | "tactical" | "wargame" | "real time tactics" | "auto battler" => {
            push("strategy")
        }
        "simulation" | "sim" | "life sim" | "farming sim" | "management" | "colony sim"
        | "driving" | "flight" | "immersive sim" | "building" => push("simulation"),
        "shooter" | "fps" | "first-person shooter" | "third-person shooter" | "hero shooter"
        | "looter shooter" | "arena shooter" | "boomer shooter" | "bullet hell"
        | "shoot 'em up" | "extraction shooter" | "tactical shooter" | "top-down shooter" => {
            push("shooter")
        }
        "survival" | "crafting" => push("survival"),
        "open world survival craft" => {
            push("sandbox");
            push("survival");
        }
        "horror" | "psychological horror" => push("horror"),
        "survival horror" => {
            push("horror");
            push("survival");
        }
        "roguelike" | "roguelite" | "traditional roguelike" => push("roguelike"),
        "action roguelike" => {
            push("action");
            push("roguelike");
        }
        "roguelike deckbuilder" => {
            push("roguelike");
            push("card");
        }
        "sandbox" | "open world" => push("sandbox"),
        "platformer" | "2d platformer" | "3d platformer" | "precision platformer"
        | "metroidvania" => push("platformer"),
        "puzzle" | "hidden object" | "logic" => push("puzzle"),
        "puzzle platformer" => {
            push("puzzle");
            push("platformer");
        }
        "card game" | "card battler" | "deckbuilding" | "board game" | "tabletop"
        | "card & board" => push("card"),
        "fighting" | "2d fighter" | "3d fighter" | "martial arts" => push("fighting"),
        "racing" | "racing & flying" | "automobile sim" | "combat racing" => push("racing"),
        "sports" | "football" | "soccer" | "basketball" | "golf" | "baseball"
        | "skateboarding" => push("sports"),
        "massively multiplayer" | "mmo" => push("mmo"),
        "mmorpg" => {
            push("mmo");
            push("rpg");
        }
        "casual" | "cozy" | "family" | "party" | "rhythm" | "music" => push("casual"),
        _ => {}
    }
    out
}

fn collect_canonical_genres<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for name in names {
        for key in canonical_genre_keys(name) {
            if seen.insert(key.clone()) {
                out.push(key);
            }
        }
    }
    out
}

fn extract_steam_tagids(meta: &Value) -> Vec<u64> {
    if let Some(tagids) = meta["tagids"].as_array() {
        return tagids.iter().filter_map(Value::as_u64).collect();
    }
    meta["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tag| tag["tagid"].as_u64())
        .collect()
}

fn steam_genres_from_meta(meta: &Value, tag_map: &HashMap<u64, String>) -> Vec<String> {
    let tagids = extract_steam_tagids(meta);
    collect_canonical_genres(tagids.iter().filter_map(|id| tag_map.get(id).map(String::as_str)))
}

#[derive(Default, Serialize, Deserialize)]
struct SteamTagMapCache {
    updated: u64,
    tags: HashMap<u64, String>,
}

#[derive(Default, Serialize, Deserialize)]
struct SteamAppGenreCache {
    updated: u64,
    apps: HashMap<u64, Vec<String>>,
}

fn load_steam_tag_map(client: &Client, cache_dir: &Path) -> HashMap<u64, String> {
    let path = cache_dir.join("steam-tags-v1.json");
    let now = util::unix_now();
    if let Ok(bytes) = std::fs::read(&path)
        && let Ok(cached) = serde_json::from_slice::<SteamTagMapCache>(&bytes)
        && !cached.tags.is_empty()
        && now.saturating_sub(cached.updated) < GENRE_CACHE_TTL_SECS
    {
        return cached.tags;
    }
    let mut tags = HashMap::new();
    if let Ok(value) = get_json(client, "https://store.steampowered.com/tagdata/populartags/english")
        && let Some(items) = value.as_array()
    {
        for item in items {
            if let (Some(id), Some(name)) = (item["tagid"].as_u64(), item["name"].as_str()) {
                tags.insert(id, name.to_owned());
            }
        }
    }
    if !tags.is_empty() {
        let _ = crate::storage::write_json(
            &path,
            &SteamTagMapCache {
                updated: now,
                tags: tags.clone(),
            },
        );
    }
    tags
}

fn user_genre_minutes(
    client: &Client,
    report: Option<&Report>,
    cache_dir: &Path,
    tag_map: &HashMap<u64, String>,
) -> HashMap<String, u64> {
    let Some(report) = report else {
        return HashMap::new();
    };
    let mut played: Vec<(u64, u64)> = report
        .catalog
        .iter()
        .filter(|game| game.store == "steam")
        .filter_map(|game| {
            let minutes = game.steam_play_history?.minutes_played?;
            let appid = game.id.parse::<u64>().ok().filter(|id| *id > 0)?;
            (minutes > 0).then_some((appid, minutes))
        })
        .collect();
    if played.is_empty() {
        return HashMap::new();
    }
    played.sort_by_key(|&(_, minutes)| std::cmp::Reverse(minutes));
    played.truncate(60);

    let path = cache_dir.join("store-genre-cache-v1.json");
    let now = util::unix_now();
    let mut cache = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<SteamAppGenreCache>(&bytes).ok())
        .filter(|c| now.saturating_sub(c.updated) < GENRE_CACHE_TTL_SECS)
        .unwrap_or(SteamAppGenreCache {
            updated: now,
            apps: HashMap::new(),
        });

    let missing: Vec<u64> = played
        .iter()
        .map(|&(appid, _)| appid)
        .filter(|appid| !cache.apps.contains_key(appid))
        .collect();
    if !missing.is_empty()
        && let Some(value) = fetch_steam_browse_items(client, &missing)
        && let Some(store_items) = value["response"]["store_items"].as_array()
    {
        for item in store_items {
            if let Some(appid) = item["appid"].as_u64().or_else(|| item["id"].as_u64()) {
                cache
                    .apps
                    .insert(appid, steam_genres_from_meta(item, tag_map));
            }
        }
        cache.updated = now;
        let _ = crate::storage::write_json(&path, &cache);
    }

    let mut totals: HashMap<String, u64> = HashMap::new();
    for (appid, minutes) in played {
        if let Some(genres) = cache.apps.get(&appid) {
            for genre in genres {
                *totals.entry(genre.clone()).or_insert(0) += minutes;
            }
        }
    }
    totals
}

fn rank_discount_listings(
    listings: &mut [StoreListing],
    candidate_genres: &HashMap<(String, String), Vec<String>>,
    genre_minutes: &HashMap<String, u64>,
    signals: &HashMap<(String, String), (Option<u64>, usize)>,
) {
    listings.sort_by_cached_key(|listing| {
        let mut best_genre_minutes = 0_u64;
        let mut best_discount = 0_u8;
        let mut best_popularity = 0_u64;
        for offer in &listing.offers {
            let key = (offer.game.store.clone(), offer.game.id.to_ascii_uppercase());
            if let Some(genres) = candidate_genres.get(&key) {
                for genre in genres {
                    if let Some(&minutes) = genre_minutes.get(genre) {
                        best_genre_minutes = best_genre_minutes.max(minutes);
                    }
                }
            }
            if let Some(pct) = offer.price.as_ref().and_then(|p| p.discount_percent) {
                best_discount = best_discount.max(pct);
            }
            if let Some((Some(pop), _)) = signals.get(&key) {
                best_popularity = best_popularity.max(*pop);
            }
        }
        (
            std::cmp::Reverse(listing.is_wishlisted()),
            std::cmp::Reverse(best_genre_minutes),
            std::cmp::Reverse(best_discount),
            std::cmp::Reverse(best_popularity),
            listing.primary.title.to_lowercase(),
        )
    });
}

fn fetch_steam_wishlist_discounts(
    client: &Client,
    appids: &[u32],
    query: &str,
) -> Vec<RawCandidate> {
    let query_lower = query.trim().to_ascii_lowercase();
    let ids_csv = appids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let url = format!(
        "https://store.steampowered.com/api/appdetails?appids={ids_csv}&filters=price_overview,basic"
    );
    let Ok(doc) = get_json(client, &url) else {
        return Vec::new();
    };
    let Some(map) = doc.as_object() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for &appid in appids {
        let key = appid.to_string();
        let Some(entry) = map.get(&key) else {
            continue;
        };
        if entry.get("success").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        let Some(data) = entry.get("data") else {
            continue;
        };
        let Some(po) = data.get("price_overview") else {
            continue;
        };
        let discount = po
            .get("discount_percent")
            .and_then(Value::as_u64)
            .and_then(|d| u8::try_from(d).ok())
            .filter(|&d| d > 0);
        let Some(discount_pct) = discount else {
            continue;
        };
        let title = data
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Steam Game")
            .to_owned();
        if !query_lower.is_empty() && !title.to_ascii_lowercase().contains(&query_lower) {
            continue;
        }
        let formatted = po
            .get("final_formatted")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if formatted.is_empty() {
            continue;
        }
        let original = po
            .get("initial_formatted")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let mut game = catalog::entry("steam", &key, &title, vec![], "store:steam:wishlist");
        game.in_library = false;
        game.store_page = Some(catalog::url(
            "Steam",
            format!("https://store.steampowered.com/app/{appid}/"),
        ));
        out.push(RawCandidate {
            game,
            price: Some(StorePrice {
                formatted,
                original,
                discount_percent: Some(discount_pct),
                is_free: false,
            }),
            coming_soon: false,
            windows_supported: true,
            linux_native: false,
            epic_namespace: None,
            popularity: None,
            store_rank: 0,
            genres: Vec::new(),
        });
    }
    out
}

fn get_json(client: &Client, url: &str) -> Result<Value, String> {
    let response = client
        .get(url)
        .timeout(REQUEST_TIMEOUT)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("request failed: {e}"))?;
    let bytes = util::read_limited(response, RESPONSE_LIMIT)
        .map_err(|e| e.to_string())?
        .ok_or("response too large")?;
    serde_json::from_slice(&bytes).map_err(|_| "invalid JSON response".into())
}

fn format_cents(cents: u64, currency: &str) -> String {
    if cents == 0 {
        return "Free".into();
    }
    let symbol = match currency {
        "USD" => "$",
        "EUR" => "€",
        "GBP" => "£",
        _ => "",
    };
    if symbol.is_empty() {
        format!("{:.2} {currency}", cents as f64 / 100.0)
    } else {
        format!("{symbol}{:.2}", cents as f64 / 100.0)
    }
}

fn format_float_price(amount: f64, currency: &str) -> String {
    if amount <= 0.004 {
        return "Free".into();
    }
    let symbol = match currency {
        "USD" => "$",
        "EUR" => "€",
        "GBP" => "£",
        _ => "",
    };
    if symbol.is_empty() {
        format!("{amount:.2} {currency}")
    } else {
        format!("{symbol}{amount:.2}")
    }
}

fn search_steam(client: &Client, query: &str) -> Result<Vec<RawCandidate>, String> {
    if query.is_empty() {
        let value = get_json(
            client,
            "https://store.steampowered.com/api/featuredcategories/?cc=US&l=english",
        )?;
        let mut items = parse_steam_featured(&value);
        enrich_steam_missing_prices(client, &mut items);
        return Ok(items);
    }
    let url = format!(
        "https://store.steampowered.com/api/storesearch/?term={}&l=english&cc=US",
        catalog::encode(query)
    );
    let value = get_json(client, &url)?;
    let mut items = parse_steam_search(&value);
    enrich_steam_missing_prices(client, &mut items);
    Ok(items)
}

fn search_steam_discounts(
    client: &Client,
    query: &str,
    tag_map: &HashMap<u64, String>,
) -> Result<Vec<RawCandidate>, String> {
    if !query.is_empty() {
        let mut items = search_steam(client, query)?;
        let appids: Vec<u64> = items
            .iter()
            .filter_map(|c| c.game.id.parse::<u64>().ok())
            .collect();
        if let Some(value) = fetch_steam_browse_items(client, &appids) {
            apply_steam_browse_metadata_with_tags(&mut items, &value, Some(tag_map));
        }
        return Ok(items);
    }

    let mut seen = HashSet::new();
    let mut appids = Vec::new();
    if let Ok(value) = get_json(
        client,
        "https://store.steampowered.com/search/results/?specials=1&category1=998&json=1&cc=US&l=english&count=40",
    ) && let Some(items) = value["items"].as_array()
    {
        for item in items {
            if let Some(logo) = item["logo"].as_str()
                && let Some(id) = extract_steam_appid_from_url(logo)
                && seen.insert(id)
            {
                appids.push(id);
                if appids.len() >= DISCOUNTS_PER_STORE_LIMIT {
                    break;
                }
            }
        }
    }
    if appids.len() < DISCOUNTS_PER_STORE_LIMIT
        && let Ok(value) = get_json(
            client,
            "https://store.steampowered.com/api/featuredcategories/?cc=US&l=english",
        )
        && let Some(items) = value["specials"]["items"].as_array()
    {
        for item in items {
            if item["type"].as_u64().is_some_and(|t| t != 0) {
                continue;
            }
            if let Some(id) = item["id"].as_u64().filter(|id| *id > 0)
                && seen.insert(id)
            {
                appids.push(id);
                if appids.len() >= DISCOUNTS_PER_STORE_LIMIT {
                    break;
                }
            }
        }
    }
    if appids.is_empty() {
        return Ok(Vec::new());
    }
    let Some(value) = fetch_steam_browse_items(client, &appids) else {
        return Ok(Vec::new());
    };
    let Some(store_items) = value["response"]["store_items"].as_array() else {
        return Ok(Vec::new());
    };
    let by_id: HashMap<u64, &Value> = store_items
        .iter()
        .filter_map(|item| {
            let id = item["appid"].as_u64().or_else(|| item["id"].as_u64())?;
            Some((id, item))
        })
        .collect();
    let mut out = Vec::new();
    for id in appids {
        let Some(meta) = by_id.get(&id) else {
            continue;
        };
        let Some(title) = meta["name"].as_str().map(str::trim).filter(|t| !t.is_empty()) else {
            continue;
        };
        let coming_soon = meta["release"]["is_coming_soon"].as_bool().unwrap_or(false);
        let price = steam_browse_price(meta, coming_soon);
        if !price
            .as_ref()
            .and_then(|p| p.discount_percent)
            .is_some_and(|pct| pct > 0)
        {
            continue;
        }
        let id_str = id.to_string();
        let mut game = catalog::entry("steam", &id_str, title, vec![], "store:steam");
        game.in_library = false;
        game.is_game = Some(true);
        game.client = "Steam".into();
        game.cover = Some(format!(
            "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{id}/library_600x900_2x.jpg"
        ));
        game.store_page = Some(catalog::url(
            "Steam",
            format!("https://store.steampowered.com/app/{id}/"),
        ));
        let store_rank = out.len();
        let platforms = &meta["platforms"];
        out.push(RawCandidate {
            game,
            price,
            coming_soon,
            windows_supported: platforms["windows"].as_bool().unwrap_or(true),
            linux_native: platforms["steamos_linux"].as_bool().unwrap_or(false),
            epic_namespace: None,
            popularity: meta["reviews"]["summary_filtered"]["review_count"].as_u64(),
            store_rank,
            genres: steam_genres_from_meta(meta, tag_map),
        });
    }
    Ok(out)
}

fn extract_steam_appid_from_url(url: &str) -> Option<u64> {
    let after = url.split("/apps/").nth(1)?;
    let digits = after.split('/').next()?;
    digits.parse::<u64>().ok().filter(|id| *id > 0)
}

fn fetch_steam_browse_items(client: &Client, appids: &[u64]) -> Option<Value> {
    if appids.is_empty() {
        return None;
    }
    let input = json!({
        "ids": appids.iter().map(|&appid| json!({ "appid": appid })).collect::<Vec<_>>(),
        "context": { "language": "english", "country_code": "US" },
        "data_request": { "include_release": true, "include_reviews": true, "include_tag_count": 10 }
    });
    let encoded = serde_json::to_string(&input).ok()?;
    let url = format!(
        "https://api.steampowered.com/IStoreBrowseService/GetItems/v1/?input_json={}",
        catalog::encode(&encoded)
    );
    get_json(client, &url).ok()
}

fn steam_browse_price(meta: &Value, coming_soon: bool) -> Option<StorePrice> {
    if coming_soon {
        return None;
    }
    let is_free_temp = meta["is_free_temporarily"].as_bool().unwrap_or(false);
    if is_free_temp {
        return Some(StorePrice {
            formatted: "Free".into(),
            original: meta["best_purchase_option"]["formatted_original_price"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            discount_percent: Some(100),
            is_free: true,
        });
    }
    if meta["is_free"].as_bool().unwrap_or(false) {
        return Some(StorePrice {
            formatted: "Free".into(),
            original: None,
            discount_percent: None,
            is_free: true,
        });
    }
    let opt = meta.get("best_purchase_option").filter(|v| v.is_object())?;
    let final_cents = opt["final_price_in_cents"]
        .as_str()
        .and_then(|s| s.parse::<u64>().ok())
        .or_else(|| opt["final_price_in_cents"].as_u64());
    let formatted = opt["formatted_final_price"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| final_cents.map(|c| format_cents(c, "USD")))?;
    let discount_percent = opt["discount_pct"]
        .as_u64()
        .filter(|d| *d > 0)
        .map(|d| d.min(100) as u8);
    let original = discount_percent.and_then(|_| {
        opt["formatted_original_price"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    });
    let is_free = final_cents == Some(0) || formatted.eq_ignore_ascii_case("free");
    Some(StorePrice {
        formatted: if is_free { "Free".into() } else { formatted },
        original,
        discount_percent,
        is_free,
    })
}

fn enrich_steam_missing_prices(client: &Client, items: &mut [RawCandidate]) {
    let appids: Vec<u64> = items
        .iter()
        .filter_map(|c| c.game.id.parse::<u64>().ok())
        .collect();
    if let Some(value) = fetch_steam_browse_items(client, &appids) {
        apply_steam_browse_metadata(items, &value);
    }
}

fn enrich_steam_item_prices(client: &Client, items: &mut [StoreItem]) {
    let missing_ids: Vec<u64> = items
        .iter()
        .filter(|item| item.game.store == "steam" && item.price.is_none())
        .filter_map(|item| item.game.id.parse::<u64>().ok())
        .collect();
    let Some(value) = fetch_steam_browse_items(client, &missing_ids) else {
        return;
    };
    let Some(store_items) = value["response"]["store_items"].as_array() else {
        return;
    };
    let by_id: HashMap<u64, &Value> = store_items
        .iter()
        .filter_map(|item| {
            let id = item["appid"].as_u64().or_else(|| item["id"].as_u64())?;
            Some((id, item))
        })
        .collect();
    for item in items
        .iter_mut()
        .filter(|item| item.game.store == "steam" && item.price.is_none())
    {
        let Ok(appid) = item.game.id.parse::<u64>() else {
            continue;
        };
        let Some(meta) = by_id.get(&appid) else {
            continue;
        };
        let coming_soon = meta["release"]["is_coming_soon"].as_bool().unwrap_or(false);
        item.price = steam_browse_price(meta, coming_soon);
    }
}

fn apply_steam_browse_metadata(items: &mut [RawCandidate], value: &Value) {
    apply_steam_browse_metadata_with_tags(items, value, None);
}

fn apply_steam_browse_metadata_with_tags(
    items: &mut [RawCandidate],
    value: &Value,
    tag_map: Option<&HashMap<u64, String>>,
) {
    let Some(store_items) = value["response"]["store_items"].as_array() else {
        return;
    };
    let by_id: HashMap<u64, &Value> = store_items
        .iter()
        .filter_map(|item| {
            let id = item["appid"].as_u64().or_else(|| item["id"].as_u64())?;
            Some((id, item))
        })
        .collect();
    for candidate in items.iter_mut() {
        let Ok(appid) = candidate.game.id.parse::<u64>() else {
            continue;
        };
        let Some(meta) = by_id.get(&appid) else {
            continue;
        };
        let coming_soon = meta["release"]["is_coming_soon"].as_bool().unwrap_or(false);
        if coming_soon {
            candidate.coming_soon = true;
        }
        if candidate.price.is_none() {
            candidate.price = steam_browse_price(meta, coming_soon);
        }
        if let Some(reviews) = meta["reviews"]["summary_filtered"]["review_count"].as_u64() {
            candidate.popularity = Some(reviews);
        }
        if let Some(tag_map) = tag_map {
            let genres = steam_genres_from_meta(meta, tag_map);
            if !genres.is_empty() {
                candidate.genres = genres;
            }
        }
    }
}

fn parse_steam_search(value: &Value) -> Vec<RawCandidate> {
    let Some(items) = value["items"].as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items.iter().take(PER_STORE_LIMIT) {
        if item["type"].as_str().is_some_and(|t| t != "app") {
            continue;
        }
        let Some(id) = item["id"].as_u64().filter(|id| *id > 0) else {
            continue;
        };
        let Some(title) = item["name"].as_str().map(str::trim).filter(|t| !t.is_empty()) else {
            continue;
        };
        let id_str = id.to_string();
        let mut game = catalog::entry("steam", &id_str, title, vec![], "store:steam");
        game.in_library = false;
        game.is_game = Some(true);
        game.client = "Steam".into();
        game.cover = Some(format!(
            "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{id}/library_600x900_2x.jpg"
        ));
        game.store_page = Some(catalog::url(
            "Steam",
            format!("https://store.steampowered.com/app/{id}/"),
        ));

        let price = item.get("price").filter(|p| p.is_object()).map(|p| {
            let currency = p["currency"].as_str().unwrap_or("USD");
            let initial = p["initial"].as_u64().unwrap_or(0);
            let final_price = p["final"].as_u64().unwrap_or(initial);
            let discount = (initial > final_price && initial > 0)
                .then(|| (((initial - final_price) * 100) / initial).min(99) as u8);
            StorePrice {
                formatted: format_cents(final_price, currency),
                original: discount.map(|_| format_cents(initial, currency)),
                discount_percent: discount,
                is_free: final_price == 0,
            }
        });

        let windows_supported = item["platforms"]["windows"].as_bool().unwrap_or(true);
        let linux_native = item["platforms"]["linux"].as_bool().unwrap_or(false);
        let store_rank = out.len();
        out.push(RawCandidate {
            game,
            price,
            coming_soon: false,
            windows_supported,
            linux_native,
            epic_namespace: None,
            popularity: None,
            store_rank,
            genres: Vec::new(),
        });
    }
    out
}

fn parse_steam_featured(value: &Value) -> Vec<RawCandidate> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for section in ["top_sellers", "specials", "new_releases"] {
        let Some(items) = value[section]["items"].as_array() else {
            continue;
        };
        for item in items {
            if out.len() >= PER_STORE_LIMIT {
                return out;
            }
            if item["type"].as_u64().is_some_and(|t| t != 0) {
                continue;
            }
            let Some(id) = item["id"].as_u64().filter(|id| *id > 0) else {
                continue;
            };
            if !seen.insert(id) {
                continue;
            }
            let Some(title) = item["name"].as_str().map(str::trim).filter(|t| !t.is_empty()) else {
                continue;
            };
            let lower = title.to_lowercase();
            if lower.starts_with("steam deck")
                || lower.starts_with("steam controller")
                || lower.starts_with("steam machine")
                || lower.starts_with("steam frame")
                || lower.starts_with("valve index")
            {
                continue;
            }
            let id_str = id.to_string();
            let mut game = catalog::entry("steam", &id_str, title, vec![], "store:steam");
            game.in_library = false;
            game.is_game = Some(true);
            game.client = "Steam".into();
            game.cover = Some(format!(
                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{id}/library_600x900_2x.jpg"
            ));
            game.store_page = Some(catalog::url(
                "Steam",
                format!("https://store.steampowered.com/app/{id}/"),
            ));
            let currency = item["currency"].as_str().unwrap_or("USD");
            let final_price = item["final_price"].as_u64();
            let original_price = item["original_price"].as_u64();
            let discount = item["discount_percent"]
                .as_u64()
                .filter(|d| *d > 0)
                .map(|d| d.min(99) as u8);
            let price = final_price.map(|fp| StorePrice {
                formatted: format_cents(fp, currency),
                original: discount
                    .and(original_price)
                    .filter(|orig| *orig > fp)
                    .map(|orig| format_cents(orig, currency)),
                discount_percent: discount,
                is_free: fp == 0,
            });
            let windows_supported = item["windows_available"].as_bool().unwrap_or(true);
            let linux_native = item["linux_available"].as_bool().unwrap_or(false);
            let store_rank = out.len();
            out.push(RawCandidate {
                game,
                price,
                coming_soon: false,
                windows_supported,
                linux_native,
                epic_namespace: None,
                popularity: None,
                store_rank,
                genres: Vec::new(),
            });
        }
    }
    out
}

fn search_xbox_cached(query: &str, report: Option<&Report>) -> Vec<RawCandidate> {
    let Some(report) = report else {
        return Vec::new();
    };
    let lower = query.to_lowercase();
    report
        .catalog
        .iter()
        .filter(|g| g.store == "xbox" && !g.xbox_console_only)
        .filter(|g| lower.is_empty() || g.title.to_lowercase().contains(&lower))
        .take(PER_STORE_LIMIT)
        .enumerate()
        .map(|(store_rank, g)| RawCandidate {
            game: g.clone(),
            price: None,
            coming_soon: false,
            windows_supported: !g.xbox_console_only,
            linux_native: false,
            epic_namespace: None,
            popularity: None,
            store_rank,
            genres: Vec::new(),
        })
        .collect()
}

fn search_xbox_discounts(
    client: &Client,
    query: &str,
    report: Option<&Report>,
) -> Result<Vec<RawCandidate>, String> {
    if !query.is_empty() {
        return search_xbox(client, query, report);
    }
    let browse = get_json(
        client,
        "https://displaycatalog.mp.microsoft.com/v7.0/productFamilies/Games/products?market=US&languages=en-US&catalogIds=1&actionFilter=Browse",
    )?;
    let ids: Vec<String> = browse["ProductIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| crate::xbox_store::product_id(id))
        .take(24)
        .map(str::to_ascii_uppercase)
        .collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let catalog_url = format!(
        "https://displaycatalog.mp.microsoft.com/v7.0/products?bigIds={}&market=US&languages=en-US",
        ids.join(",")
    );
    let data = get_json(client, &catalog_url)?;
    Ok(parse_xbox_products(&data, &ids))
}

fn search_xbox(
    client: &Client,
    query: &str,
    report: Option<&Report>,
) -> Result<Vec<RawCandidate>, String> {
    if query.is_empty() {
        return Ok(search_xbox_cached(query, report));
    }
    let suggest_url = format!(
        "https://www.microsoft.com/msstoreapiprod/api/autosuggest?market=en-US&clientId=7F27B536-CF6B-4C65-8638-A0F8CBDFCA65&sources=DCatAll-Products&filter=%2BClientType%3AStoreWeb&counts=16&query={}",
        catalog::encode(query)
    );
    let suggest = get_json(client, &suggest_url)?;
    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    if let Some(report) = report {
        let lower = query.to_lowercase();
        for game in &report.catalog {
            if game.store == "xbox"
                && crate::xbox_store::product_id(&game.id)
                && game.title.to_lowercase().contains(&lower)
            {
                let upper = game.id.to_ascii_uppercase();
                if seen.insert(upper.clone()) {
                    ids.push(upper);
                    if ids.len() >= 4 {
                        break;
                    }
                }
            }
        }
    }
    for id in extract_xbox_suggest_ids(&suggest) {
        if seen.insert(id.clone()) {
            ids.push(id);
            if ids.len() >= PER_STORE_LIMIT {
                break;
            }
        }
    }
    if ids.is_empty() {
        return Ok(search_xbox_cached(query, report));
    }
    let catalog_url = format!(
        "https://displaycatalog.mp.microsoft.com/v7.0/products?bigIds={}&market=US&languages=en-US",
        ids.join(",")
    );
    let data = get_json(client, &catalog_url)?;
    Ok(parse_xbox_products(&data, &ids))
}

fn extract_xbox_suggest_ids(value: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    let Some(sets) = value["ResultSets"].as_array() else {
        return ids;
    };
    for set in sets {
        let Some(suggests) = set["Suggests"].as_array() else {
            continue;
        };
        for item in suggests {
            let is_game = item["Source"].as_str() == Some("Game")
                || item["Metas"].as_array().is_some_and(|metas| {
                    metas.iter().any(|m| {
                        m["Key"] == "ProductType"
                            && m["Value"]
                                .as_str()
                                .is_some_and(|v| v.eq_ignore_ascii_case("Games"))
                    })
                });
            if !is_game {
                continue;
            }
            let id = item["Metas"]
                .as_array()
                .and_then(|metas| {
                    metas
                        .iter()
                        .find(|m| m["Key"] == "BigCatalogId")
                        .and_then(|m| m["Value"].as_str())
                })
                .filter(|id| crate::xbox_store::product_id(id));
            if let Some(id) = id {
                let upper = id.to_ascii_uppercase();
                if seen.insert(upper.clone()) {
                    ids.push(upper);
                    if ids.len() >= PER_STORE_LIMIT {
                        return ids;
                    }
                }
            }
        }
    }
    ids
}

fn parse_xbox_products(value: &Value, order: &[String]) -> Vec<RawCandidate> {
    let Some(products) = value["Products"].as_array() else {
        return Vec::new();
    };
    let mut by_id: BTreeMap<String, RawCandidate> = BTreeMap::new();
    let now = util::unix_now();
    for product in products {
        let Some(id) = product["ProductId"]
            .as_str()
            .filter(|id| crate::xbox_store::product_id(id))
        else {
            continue;
        };
        if product["ProductKind"].as_str() != Some("Game") {
            continue;
        }
        let Some(local) = product["LocalizedProperties"].as_array().and_then(|a| a.first()) else {
            continue;
        };
        let Some(title) = local["ProductTitle"]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        else {
            continue;
        };
        let mut game = catalog::entry("xbox", id, title, vec![], "store:xbox");
        game.in_library = false;
        game.is_game = Some(true);
        game.client = "Xbox".into();
        let support = ferestre::package_support(product);
        game.xbox_console_only = support == PackageSupport::ConsoleOnly;
        game.ferestre_unsupported_package =
            cfg!(target_os = "linux") && support == PackageSupport::Unsupported;
        game.ferestre_pc_package = support == PackageSupport::Msixvc;

        game.cover = local["Images"]
            .as_array()
            .and_then(|images| {
                images
                    .iter()
                    .find(|image| image["ImagePurpose"] == "Poster")
                    .or_else(|| images.iter().find(|image| image["ImagePurpose"] == "BoxArt"))
            })
            .and_then(|image| image["Uri"].as_str())
            .and_then(|uri| {
                let uri = if uri.starts_with("//") {
                    format!("https:{uri}")
                } else {
                    uri.to_owned()
                };
                let mut url = reqwest::Url::parse(&uri).ok()?;
                if url.scheme() != "https" {
                    return None;
                }
                url.query_pairs_mut().append_pair("w", "272");
                Some(url.into())
            });
        game.store_page = Some(catalog::url(
            "Xbox",
            format!("https://www.xbox.com/games/store/_/{id}"),
        ));

        let mut best_price: Option<StorePrice> = None;
        let mut game_pass = false;
        if let Some(skus) = product["DisplaySkuAvailabilities"].as_array() {
            for sku in skus {
                for avail in sku["Availabilities"].as_array().into_iter().flatten() {
                    if avail["RemediationRequired"] == true {
                        game_pass = true;
                        continue;
                    }
                    let actions = avail["Actions"].as_array();
                    let can_buy = actions.is_some_and(|a| {
                        a.iter().any(|x| x.as_str() == Some("Purchase"))
                    });
                    if !can_buy {
                        continue;
                    }
                    let price_obj = &avail["OrderManagementData"]["Price"];
                    let Some(list_price) = price_obj["ListPrice"].as_f64() else {
                        continue;
                    };
                    let msrp = price_obj["MSRP"].as_f64().unwrap_or(list_price);
                    let currency = price_obj["CurrencyCode"].as_str().unwrap_or("USD");
                    let discount = (msrp > list_price + 0.01 && msrp > 0.0)
                        .then(|| (((msrp - list_price) / msrp) * 100.0).round().min(99.0) as u8);
                    let candidate_price = StorePrice {
                        formatted: format_float_price(list_price, currency),
                        original: discount.map(|_| format_float_price(msrp, currency)),
                        discount_percent: discount,
                        is_free: list_price <= 0.004,
                    };
                    if best_price.is_none() || (!candidate_price.is_free && best_price.as_ref().is_some_and(|p| p.is_free)) {
                        best_price = Some(candidate_price);
                    }
                }
            }
        }
        game.game_pass = game_pass;

        let coming_soon = product["MarketProperties"]
            .as_array()
            .and_then(|m| m.first())
            .and_then(|m| m["OriginalReleaseDate"].as_str())
            .and_then(|date| chrono::DateTime::parse_from_rfc3339(date).ok())
            .is_some_and(|dt| dt.timestamp() > now as i64);

        let popularity = product["MarketProperties"]
            .as_array()
            .and_then(|m| m.first())
            .and_then(|m| m["UsageData"].as_array())
            .and_then(|usage| {
                usage
                    .iter()
                    .find(|u| u["AggregateTimeSpan"].as_str() == Some("AllTime"))
                    .or_else(|| usage.first())
            })
            .and_then(|u| u["RatingCount"].as_u64());

        let genres = collect_canonical_genres(
            product["Properties"]["Categories"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .chain(product["Properties"]["Category"].as_str()),
        );

        by_id.insert(
            id.to_ascii_uppercase(),
            RawCandidate {
                game,
                price: best_price,
                coming_soon,
                windows_supported: support != PackageSupport::ConsoleOnly,
                linux_native: false,
                epic_namespace: None,
                popularity,
                store_rank: 0,
                genres,
            },
        );
    }

    let mut out = Vec::new();
    for id in order {
        if let Some(mut item) = by_id.remove(&id.to_ascii_uppercase()) {
            item.store_rank = out.len();
            out.push(item);
        }
    }
    for mut item in by_id.into_values() {
        item.store_rank = out.len();
        out.push(item);
    }
    out
}

fn search_epic_with_sale(
    client: &Client,
    query: &str,
    store_key: &str,
    on_sale: bool,
) -> Result<Vec<RawCandidate>, String> {
    let sort_by = if on_sale || !query.is_empty() {
        "relevancy"
    } else {
        "effectiveDate"
    };
    let count = if on_sale && query.is_empty() {
        DISCOUNTS_PER_STORE_LIMIT
    } else {
        PER_STORE_LIMIT
    };
    let gql = r#"query searchStoreQuery($keywords: String, $count: Int, $country: String!, $locale: String, $sortBy: String, $onSale: Boolean) {
      Catalog {
        searchStore(keywords: $keywords, count: $count, country: $country, locale: $locale, category: "games/edition/base", sortBy: $sortBy, sortDir: "DESC", onSale: $onSale) {
          elements {
            title id namespace productSlug urlSlug prePurchase effectiveDate
            catalogNs { mappings(pageType: "productHome") { pageSlug } }
            tags { name groupName }
            keyImages { type url }
            price(country: $country) {
              totalPrice {
                discountPrice originalPrice currencyCode
                fmtPrice { originalPrice discountPrice }
              }
            }
          }
        }
      }
    }"#;
    let body = json!({
        "query": gql,
        "variables": {
            "keywords": query,
            "count": count,
            "country": "US",
            "locale": "en-US",
            "sortBy": sort_by,
            "onSale": on_sale.then_some(true),
        }
    });
    let response = client
        .post("https://store.epicgames.com/graphql")
        .timeout(REQUEST_TIMEOUT)
        .json(&body)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Epic search failed: {e}"))?;
    let bytes = util::read_limited(response, RESPONSE_LIMIT)
        .map_err(|e| e.to_string())?
        .ok_or("Epic response too large")?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid Epic response")?;
    Ok(parse_epic_search(&value, store_key))
}

fn parse_epic_search(value: &Value, store_key: &str) -> Vec<RawCandidate> {
    let Some(elements) = value["data"]["Catalog"]["searchStore"]["elements"].as_array() else {
        return Vec::new();
    };
    let now = util::unix_now();
    let client_label = if store_key == "epic_v2" {
        "Epic v2"
    } else {
        "Epic"
    };
    let mut out = Vec::new();
    for el in elements.iter().take(DISCOUNTS_PER_STORE_LIMIT) {
        let Some(id) = el["id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(title) = el["title"].as_str().map(str::trim).filter(|t| !t.is_empty()) else {
            continue;
        };
        let slug = el["catalogNs"]["mappings"]
            .as_array()
            .and_then(|m| m.first())
            .and_then(|m| m["pageSlug"].as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| el["productSlug"].as_str().filter(|s| !s.is_empty()))
            .or_else(|| el["urlSlug"].as_str().filter(|s| !s.is_empty()));
        let cover = el["keyImages"]
            .as_array()
            .and_then(|images| {
                ["OfferImageTall", "DieselStoreFrontTall", "Thumbnail", "OfferImageWide"]
                    .into_iter()
                    .find_map(|kind| {
                        images.iter().find_map(|img| {
                            (img["type"].as_str() == Some(kind))
                                .then(|| img["url"].as_str())
                                .flatten()
                                .filter(|u| u.starts_with("https://"))
                        })
                    })
            })
            .map(str::to_owned);

        let mut game = catalog::entry(store_key, id, title, vec![], &format!("store:{store_key}"));
        game.in_library = false;
        game.is_game = Some(true);
        game.client = client_label.into();
        game.cover = cover;
        if let Some(slug) = slug {
            let slug = slug.trim_end_matches("/home");
            game.store_page = Some(catalog::url(
                client_label,
                format!("https://store.epicgames.com/p/{slug}"),
            ));
        }

        let price = el["price"]["totalPrice"].as_object().and_then(|tp| {
            let discount_price = tp.get("discountPrice")?.as_u64()?;
            let original_price = tp.get("originalPrice").and_then(Value::as_u64).unwrap_or(discount_price);
            let fmt = tp.get("fmtPrice");
            let fmt_discount = fmt
                .and_then(|f| f["discountPrice"].as_str())
                .filter(|s| !s.is_empty());
            let fmt_original = fmt
                .and_then(|f| f["originalPrice"].as_str())
                .filter(|s| !s.is_empty());
            let currency = tp.get("currencyCode").and_then(Value::as_str).unwrap_or("USD");
            let is_free = discount_price == 0;
            let formatted = if is_free {
                "Free".into()
            } else {
                fmt_discount
                    .map(str::to_owned)
                    .unwrap_or_else(|| format_cents(discount_price, currency))
            };
            let discount = (original_price > discount_price && original_price > 0)
                .then(|| (((original_price - discount_price) * 100) / original_price).min(99) as u8);
            Some(StorePrice {
                formatted,
                original: discount.map(|_| {
                    fmt_original
                        .map(str::to_owned)
                        .unwrap_or_else(|| format_cents(original_price, currency))
                }),
                discount_percent: discount,
                is_free,
            })
        });

        let coming_soon = el["prePurchase"].as_bool().unwrap_or(false)
            || el["effectiveDate"]
                .as_str()
                .and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok())
                .is_some_and(|dt| dt.timestamp() > now as i64);

        let epic_namespace = el["namespace"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let genres = collect_canonical_genres(
            el["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|t| t["groupName"].as_str() == Some("genre"))
                .filter_map(|t| t["name"].as_str()),
        );

        let store_rank = out.len();
        out.push(RawCandidate {
            game,
            price,
            coming_soon,
            windows_supported: true,
            linux_native: false,
            epic_namespace,
            popularity: None,
            store_rank,
            genres,
        });
    }
    out
}

fn search_ea(client: &Client, query: &str) -> Result<Vec<RawCandidate>, String> {
    let body = json!({
        "query": query,
        "context": {
            "address_country": "US",
            "language": "en-US",
            "currency": "USD"
        },
        "pagination": {
            "limit": 24
        }
    });
    let response = client
        .post("https://store.ea.com/commerce/api/catalog/search")
        .timeout(REQUEST_TIMEOUT)
        .header("request-id", format!("raesir-store-{}", util::unix_now()))
        .header("ucp-agent", "Raesir/0.1")
        .json(&body)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("EA search failed: {e}"))?;
    let bytes = util::read_limited(response, RESPONSE_LIMIT)
        .map_err(|e| e.to_string())?
        .ok_or("EA response too large")?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid EA response")?;
    Ok(parse_ea_search(&value))
}

fn parse_ea_search(value: &Value) -> Vec<RawCandidate> {
    let Some(products) = value["products"].as_array() else {
        return Vec::new();
    };
    let mut base_games = Vec::new();
    let mut extras = Vec::new();
    for product in products {
        let Some(id) = product["id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(title) = product["title"].as_str().map(str::trim).filter(|t| !t.is_empty()) else {
            continue;
        };
        let lower = title.to_lowercase();
        let is_addon = lower.contains("shortcut kit")
            || lower.contains("upgrade")
            || lower.contains("points")
            || lower.contains("coins")
            || lower.contains("expansion pack")
            || lower.contains("stuff pack")
            || lower.contains("premium pass");

        let images: Vec<&str> = product["media"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["type"].as_str() == Some("image"))
            .filter_map(|m| m["url"].as_str())
            .filter(|u| u.starts_with("https://"))
            .collect();
        let cover = images
            .iter()
            .find(|u| u.contains("9x16") || u.contains("pack-front"))
            .or_else(|| images.first())
            .map(|s| (*s).to_owned());

        let mut game = catalog::entry("ea", id, title, vec![], "store:ea");
        game.in_library = false;
        game.is_game = Some(true);
        game.client = "EA app".into();
        game.cover = cover;
        game.store_page = Some(catalog::url(
            "EA app",
            format!(
                "https://store.ea.com/commerce/app/products/{}",
                catalog::encode(id)
            ),
        ));

        let price = product["price_range"]["min"]
            .as_object()
            .or_else(|| {
                product["variants"]
                    .as_array()
                    .and_then(|v| v.first())
                    .and_then(|v| v["price"].as_object())
            })
            .and_then(|p| {
                let amount = p.get("amount")?.as_u64()?;
                let currency = p.get("currency").and_then(Value::as_str).unwrap_or("USD");
                Some(StorePrice {
                    formatted: format_cents(amount, currency),
                    original: None,
                    discount_percent: None,
                    is_free: amount == 0,
                })
            });

        let candidate = RawCandidate {
            game,
            price,
            coming_soon: false,
            windows_supported: true,
            linux_native: false,
            epic_namespace: None,
            popularity: None,
            store_rank: 0,
            genres: Vec::new(),
        };
        if is_addon {
            extras.push(candidate);
        } else {
            base_games.push(candidate);
        }
    }
    if base_games.len() >= 4 {
        base_games.truncate(PER_STORE_LIMIT);
    } else {
        base_games.extend(extras);
        base_games.truncate(PER_STORE_LIMIT);
    }
    for (rank, item) in base_games.iter_mut().enumerate() {
        item.store_rank = rank;
    }
    base_games
}

fn ubisoft_algolia_creds(client: &Client) -> Result<(String, String), String> {
    if let Some(creds) = UBISOFT_ALGOLIA
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return Ok(creds);
    }
    let response = client
        .get("https://store.ubisoft.com/us/search?q=&lang=en_US")
        .timeout(REQUEST_TIMEOUT)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Ubisoft store page unavailable: {e}"))?;
    let bytes = util::read_limited(response, RESPONSE_LIMIT)
        .map_err(|e| e.to_string())?
        .ok_or("Ubisoft store page too large")?;
    let html = String::from_utf8_lossy(&bytes);
    let key = html
        .split_once("apiKey: \"")
        .and_then(|(_, s)| s.split('"').next())
        .filter(|s| !s.is_empty())
        .ok_or("Ubisoft search key missing")?
        .to_owned();
    let app = html
        .split_once("appId: \"")
        .and_then(|(_, s)| s.split('"').next())
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric()))
        .ok_or("Ubisoft search app ID missing")?
        .to_owned();
    *UBISOFT_ALGOLIA.lock().unwrap_or_else(|e| e.into_inner()) = Some((app.clone(), key.clone()));
    Ok((app, key))
}

fn search_ubisoft(client: &Client, query: &str) -> Result<Vec<RawCandidate>, String> {
    let (app, key) = ubisoft_algolia_creds(client)?;
    let url = format!(
        "https://{}-dsn.algolia.net/1/indexes/production__us_ubisoft__products__en_US__best_sellers?query={}&hitsPerPage=24&facetFilters=%5B%22product_type%3AGames%22%5D",
        app.to_lowercase(),
        catalog::encode(query)
    );
    let response = client
        .get(&url)
        .timeout(REQUEST_TIMEOUT)
        .header("X-Algolia-Application-Id", &app)
        .header("X-Algolia-API-Key", &key)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Ubisoft search failed: {e}"))?;
    let bytes = util::read_limited(response, RESPONSE_LIMIT)
        .map_err(|e| e.to_string())?
        .ok_or("Ubisoft search response too large")?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid Ubisoft response")?;
    Ok(parse_ubisoft_search(&value))
}

fn parse_ubisoft_search(value: &Value) -> Vec<RawCandidate> {
    let Some(hits) = value["hits"].as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for hit in hits {
        if out.len() >= PER_STORE_LIMIT {
            break;
        }
        if hit["product_type"].as_str().is_some_and(|t| t != "Games") {
            continue;
        }
        let Some(id) = hit["objectID"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(title) = hit["name"]
            .as_str()
            .or_else(|| hit["title"].as_str())
            .map(str::trim)
            .filter(|t| !t.is_empty())
        else {
            continue;
        };
        let platform = hit["Platform"].as_str().unwrap_or("");
        let windows_supported = platform.is_empty()
            || platform.to_ascii_lowercase().contains("pc")
            || platform.to_ascii_lowercase().contains("windows");

        let mut game = catalog::entry("ubisoft", id, title, vec![], "store:ubisoft");
        game.in_library = false;
        game.is_game = Some(true);
        game.client = "Ubisoft Connect".into();
        game.cover = hit["image_link"]
            .as_str()
            .filter(|u| u.starts_with("https://"))
            .map(str::to_owned);
        if let Some(url) = hit["url"].as_str().filter(|u| !u.is_empty()) {
            let full = if url.starts_with("https://") {
                url.to_owned()
            } else if url.starts_with('/') {
                format!("https://store.ubisoft.com{url}")
            } else {
                format!("https://store.ubisoft.com/{url}")
            };
            game.store_page = Some(catalog::url("Ubisoft Connect", full));
        }

        let is_free = hit["Free_offer"].as_bool().unwrap_or(false);
        let current = hit["price"]["USD"].as_f64();
        let default_price = hit["default_price"].as_f64();
        let promo = hit["promotion_percentage"]
            .as_u64()
            .filter(|p| *p > 0)
            .map(|p| p.min(99) as u8);
        let price = if is_free {
            Some(StorePrice {
                formatted: "Free".into(),
                original: None,
                discount_percent: None,
                is_free: true,
            })
        } else {
            current.map(|amount| {
                let original = default_price
                    .filter(|orig| *orig > amount + 0.01)
                    .map(|orig| format_float_price(orig, "USD"));
                StorePrice {
                    formatted: format_float_price(amount, "USD"),
                    original,
                    discount_percent: promo,
                    is_free: amount <= 0.004,
                }
            })
        };

        let coming_soon = hit["comingSoon"].as_bool().unwrap_or(false)
            || hit["preorder"].as_bool().unwrap_or(false);

        let store_rank = out.len();
        out.push(RawCandidate {
            game,
            price,
            coming_soon,
            windows_supported,
            linux_native: false,
            epic_namespace: None,
            popularity: None,
            store_rank,
            genres: Vec::new(),
        });
    }
    out
}

fn search_wargaming(query: &str) -> Vec<RawCandidate> {
    const CATALOG: [(&str, &str, &str, &str); 4] = [
        (
            "WOT.NA.PRODUCTION",
            "World of Tanks",
            "https://worldoftanks.com/en/game/",
            "1407200",
        ),
        (
            "WOWS.NA.PRODUCTION",
            "World of Warships",
            "https://worldofwarships.com/en/content/game/",
            "552990",
        ),
        (
            "WOWP.NA.PRODUCTION",
            "World of Warplanes",
            "https://worldofwarplanes.com/en/game/",
            "790710",
        ),
        (
            "WOTB.NA.PRODUCTION",
            "World of Tanks Blitz",
            "https://wotblitz.com/en/",
            "444200",
        ),
    ];
    let lower = query.to_lowercase();
    CATALOG
        .into_iter()
        .filter(|(_, title, _, _)| lower.is_empty() || title.to_lowercase().contains(&lower))
        .enumerate()
        .map(|(store_rank, (id, title, store_url, steam_id))| {
            let mut game = catalog::entry("wargaming", id, title, vec![], "store:wargaming");
            game.in_library = false;
            game.is_game = Some(true);
            game.client = "Wargaming Game Center".into();
            game.cover = Some(format!(
                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{steam_id}/library_600x900_2x.jpg"
            ));
            game.store_page = Some(catalog::url("Wargaming Game Center", store_url.into()));
            RawCandidate {
                game,
                price: Some(StorePrice {
                    formatted: "Free".into(),
                    original: None,
                    discount_percent: None,
                    is_free: true,
                }),
                coming_soon: false,
                windows_supported: true,
                linux_native: false,
                epic_namespace: None,
                popularity: None,
                store_rank,
                genres: Vec::new(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FerestreTest;

    fn empty_context(host_os: Os) -> EligibilityContext<'static> {
        EligibilityContext {
            host_os,
            owned_by_key: HashMap::new(),
            owned_by_title: HashMap::new(),
            game_pass_ids: HashSet::new(),
            game_pass_titles: HashSet::new(),
            detected_providers: HashSet::from([ProviderId::Steam, ProviderId::Xbox]),
            proton_ratings: HashMap::new(),
            xbox_steam_editions: HashMap::new(),
            _phantom: std::marker::PhantomData,
        }
    }

    #[test]
    fn eligibility_checks_ownership_game_pass_console_only_and_os_compatibility() {
        let mut ctx = empty_context(Os::Linux);
        ctx.owned_by_title
            .insert(catalog::title_key("Hades"), "Steam".into());
        ctx.proton_ratings.insert(1091500, Tier::Gold);
        ctx.proton_ratings.insert(999999, Tier::Borked);

        let owned_elsewhere = catalog::entry("epic", "hades-epic", "Hades", vec![], "store:epic");
        let res = evaluate_eligibility(&owned_elsewhere, false, true, false, false, None, &ctx);
        assert_eq!(res.verdict, EligibilityVerdict::AlreadyOwned);
        assert!(!res.can_purchase);
        assert!(res.headline.contains("Steam"));
        assert!(res.detail.contains("Buying again"));

        let free_elsewhere = evaluate_eligibility(&owned_elsewhere, false, true, false, true, None, &ctx);
        assert_eq!(free_elsewhere.verdict, EligibilityVerdict::AlreadyOwned);
        assert!(free_elsewhere.detail.contains("Also free"));
        assert!(!free_elsewhere.detail.contains("Buying again"));

        let mut gp = catalog::entry("xbox", "9MVXMVT8ZKWC", "Minecraft", vec![], "store:xbox");
        gp.game_pass = true;
        gp.ferestre_pc_package = true;
        let res = evaluate_eligibility(&gp, false, true, false, false, None, &ctx);
        assert_eq!(res.verdict, EligibilityVerdict::IncludedInGamePass);
        assert!(res.can_purchase);

        let mut console_only =
            catalog::entry("xbox", "9CONSOLEONLY", "Console Exclusive", vec![], "store:xbox");
        console_only.xbox_console_only = true;
        let res = evaluate_eligibility(&console_only, false, false, false, false, None, &ctx);
        assert_eq!(res.verdict, EligibilityVerdict::Unavailable);
        assert!(!res.can_purchase);

        let mut unsupported_xbox =
            catalog::entry("xbox", "9UNSUPP00000", "UWP Game", vec![], "store:xbox");
        unsupported_xbox.ferestre_unsupported_package = true;
        let res = evaluate_eligibility(&unsupported_xbox, false, true, false, false, None, &ctx);
        assert_eq!(res.verdict, EligibilityVerdict::Incompatible);
        assert!(!res.can_purchase);

        let mut verified_xbox =
            catalog::entry("xbox", "9VERIFIED000", "Verified Xbox", vec![], "store:xbox");
        verified_xbox.ferestre_pc_package = true;
        verified_xbox.ferestre_test = Some(FerestreTest {
            state: FerestreState::Playable,
            last_verified: Some("2026-01-01".into()),
            summary: None,
        });
        let res = evaluate_eligibility(&verified_xbox, false, true, false, false, None, &ctx);
        assert_eq!(res.verdict, EligibilityVerdict::Eligible);
        assert!(res.can_purchase);

        let steam_gold = catalog::entry("steam", "1091500", "Cyberpunk 2077", vec![], "store:steam");
        let res = evaluate_eligibility(&steam_gold, false, true, false, false, None, &ctx);
        assert_eq!(res.verdict, EligibilityVerdict::Eligible);
        assert!(res.headline.contains("Gold"));

        let steam_borked = catalog::entry("steam", "999999", "Anticheat Game", vec![], "store:steam");
        let res = evaluate_eligibility(&steam_borked, false, true, false, false, None, &ctx);
        assert_eq!(res.verdict, EligibilityVerdict::Incompatible);
        assert!(!res.can_purchase);

        let win_ctx = empty_context(Os::Windows);
        let res = evaluate_eligibility(&steam_borked, false, true, false, false, None, &win_ctx);
        assert_eq!(res.verdict, EligibilityVerdict::Eligible);
        assert!(res.can_purchase);
    }

    #[test]
    fn store_parsers_extract_prices_covers_and_metadata() {
        let steam = parse_steam_search(&json!({
            "items": [{
                "type": "app",
                "id": 1091500,
                "name": "Cyberpunk 2077",
                "price": {"currency": "USD", "initial": 5999, "final": 1799},
                "platforms": {"windows": true, "linux": false}
            }]
        }));
        assert_eq!(steam.len(), 1);
        assert_eq!(steam[0].price.as_ref().unwrap().formatted, "$17.99");
        assert_eq!(steam[0].price.as_ref().unwrap().discount_percent, Some(70));
        assert!(steam[0].windows_supported && !steam[0].linux_native);

        let epic = parse_epic_search(
            &json!({
                "data": {"Catalog": {"searchStore": {"elements": [{
                    "title": "Alan Wake 2",
                    "id": "offer-1",
                    "catalogNs": {"mappings": [{"pageSlug": "alan-wake-2"}]},
                    "keyImages": [{"type": "OfferImageTall", "url": "https://cdn1.epicgames.com/tall.jpg"}],
                    "price": {"totalPrice": {"originalPrice": 4999, "discountPrice": 2499, "currencyCode": "USD", "fmtPrice": {"originalPrice": "$49.99", "discountPrice": "$24.99"}}},
                    "prePurchase": false
                }]}}}
            }),
            "epic_v2",
        );
        assert_eq!(epic.len(), 1);
        assert_eq!(epic[0].game.store, "epic_v2");
        assert_eq!(epic[0].price.as_ref().unwrap().formatted, "$24.99");
        assert_eq!(epic[0].price.as_ref().unwrap().discount_percent, Some(50));

        let ubisoft = parse_ubisoft_search(&json!({
            "hits": [
                {"objectID": "dlc1", "name": "R6 Credits", "product_type": "DLCs"},
                {"objectID": "game1", "name": "Assassin's Creed Mirage", "product_type": "Games", "Platform": "PC (Digital)", "url": "/us/mirage/game1.html", "image_link": "https://store.ubisoft.com/mirage.jpg", "price": {"USD": 24.99}, "default_price": 49.99, "promotion_percentage": 50}
            ]
        }));
        assert_eq!(ubisoft.len(), 1);
        assert_eq!(ubisoft[0].game.title, "Assassin's Creed Mirage");
        assert_eq!(ubisoft[0].price.as_ref().unwrap().formatted, "$24.99");
        assert_eq!(ubisoft[0].price.as_ref().unwrap().discount_percent, Some(50));

        let wg = search_wargaming("ships");
        assert_eq!(wg.len(), 1);
        assert_eq!(wg[0].game.title, "World of Warships");
        assert!(wg[0].price.as_ref().unwrap().is_free);
    }

    #[test]
    fn deduplicates_epic_and_epic_v2_when_both_enabled() {
        let stores = vec!["steam".into(), "epic".into(), "epic_v2".into()];
        assert_eq!(
            deduplicate_store_targets(&stores),
            vec!["steam".to_string(), "epic_v2".to_string()]
        );
        assert_eq!(
            deduplicate_store_targets(&["epic".into()]),
            vec!["epic".to_string()]
        );
    }

    #[test]
    fn store_group_key_strips_stacked_platform_and_standard_edition_suffixes() {
        let mk = |store, id, title| catalog::entry(store, id, title, vec![], "fixture");
        assert_eq!(
            store_group_key(&mk("xbox", "1", "DOOM Eternal Standard Edition (PC)")),
            store_group_key(&mk("steam", "782330", "DOOM Eternal"))
        );
        assert_eq!(
            store_group_key(&mk("xbox", "2", "Dead by Daylight Windows")),
            store_group_key(&mk("steam", "381210", "Dead by Daylight"))
        );
        assert_eq!(
            store_group_key(&mk(
                "xbox",
                "3",
                "Call of Duty®: Black Ops 6 - Standard Edition (Windows)"
            )),
            store_group_key(&mk("steam", "4", "Call of Duty: Black Ops 6"))
        );
        assert_eq!(
            store_group_key(&mk("xbox", "5", "Cities: Skylines - Windows 10 Edition")),
            store_group_key(&mk("steam", "6", "Cities: Skylines"))
        );
        assert_eq!(store_group_key(&mk("steam", "7", "NPC")), "npc");
        assert_ne!(
            store_group_key(&mk("xbox", "8", "DOOM Eternal: The Ancient Gods - Part One (PC)")),
            store_group_key(&mk("steam", "782330", "DOOM Eternal"))
        );
    }

    #[test]
    fn groups_same_game_across_platforms_into_one_listing_preserving_per_store_ownership() {
        let ctx = empty_context(Os::Linux);
        let mk = |store: &str, id: &str, title: &str, price: &str, owned: bool, gp: bool| {
            let mut game = catalog::entry(store, id, title, vec![], &format!("store:{store}"));
            game.game_pass = gp;
            game.in_library = owned;
            StoreItem {
                eligibility: evaluate_eligibility(&game, false, true, false, false, None, &ctx),
                game,
                price: Some(StorePrice {
                    formatted: price.into(),
                    original: None,
                    discount_percent: None,
                    is_free: false,
                }),
                coming_soon: false,
                windows_supported: true,
                linux_native: false,
                owned_on_store: owned,
                wishlisted: false,
                epic_namespace: None,
            }
        };
        let listings = group_store_items(
            vec![
                mk("steam", "1091500", "Cyberpunk 2077", "$17.99", false, false),
                mk("epic_v2", "cp77-epic", "Cyberpunk 2077", "$59.99", false, false),
                mk("xbox", "9BX3M8L83BBR", "Cyberpunk 2077", "$17.99", true, true),
                mk("xbox", "9ULTIMATE000", "Cyberpunk 2077: Ultimate Edition", "$31.99", false, false),
            ],
            Os::Linux,
        );
        assert_eq!(listings.len(), 2);
        assert_eq!(listings[0].offers.len(), 3);
        assert_eq!(listings[0].offers[0].game.store, "xbox");
        assert!(listings[0].offers[0].owned_on_store);
        assert!(!listings[0].offers[1].owned_on_store);
        assert!(listings[0].primary.game_pass);
        assert_eq!(listings[1].offers.len(), 1);
    }

    #[test]
    fn appends_owned_library_platforms_even_when_store_search_omits_them() {
        let mut owned_xbox = catalog::entry("xbox", "BT5P2X999VH2", "Fortnite", vec![], "ferestre");
        owned_xbox.in_library = true;
        owned_xbox.game_pass = true;
        let report: Report = serde_json::from_value(json!({
            "host_os": "linux",
            "games": [],
            "libraries": [],
            "volumes": [],
            "warnings": [],
            "owned_account": null,
            "catalog": [owned_xbox],
        }))
        .unwrap();
        let ctx = EligibilityContext::build(Os::Linux, Some(&report), &[], Path::new("/nonexistent"));
        let epic_game = catalog::entry("epic_v2", "fortnite-epic", "Fortnite", vec![], "store:epic_v2");
        let mut items = vec![StoreItem {
            eligibility: evaluate_eligibility(&epic_game, false, true, false, true, None, &ctx),
            game: epic_game,
            price: Some(StorePrice {
                formatted: "Free".into(),
                original: None,
                discount_percent: None,
                is_free: true,
            }),
            coming_soon: false,
            windows_supported: true,
            linux_native: false,
            owned_on_store: false,
            wishlisted: false,
            epic_namespace: None,
        }];
        append_matching_owned_entries(&mut items, &report, &ctx);
        let listings = group_store_items(items, Os::Linux);
        assert_eq!(listings.len(), 1);
        assert_eq!(listings[0].offers.len(), 2);
        assert_eq!(listings[0].offers[0].game.store, "xbox");
        assert!(listings[0].offers[0].owned_on_store);
        assert_eq!(listings[0].offers[1].game.store, "epic_v2");
        assert!(!listings[0].offers[1].owned_on_store);
    }

    #[test]
    fn epic_search_preserves_offer_namespace_for_checkout() {
        let payload = json!({
            "data": {
                "Catalog": {
                    "searchStore": {
                        "elements": [{
                            "title": "Fortnite",
                            "id": "09176f4ff7564bbbb499bbe20bd6348f",
                            "namespace": "fn",
                            "productSlug": "fortnite",
                            "price": {
                                "totalPrice": {
                                    "discountPrice": 0,
                                    "originalPrice": 0,
                                    "currencyCode": "USD",
                                    "fmtPrice": { "discountPrice": "0", "originalPrice": "0" }
                                }
                            }
                        }]
                    }
                }
            }
        });
        let items = parse_epic_search(&payload, "epic_v2");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].epic_namespace.as_deref(), Some("fn"));
        assert_eq!(items[0].game.id, "09176f4ff7564bbbb499bbe20bd6348f");
    }

    #[test]
    fn steam_browse_metadata_marks_free_games_and_coming_soon() {
        let search_json = json!({
            "items": [
                { "type": "app", "id": 1714040, "name": "Super Auto Pets", "platforms": { "windows": true, "linux": true } },
                { "type": "app", "id": 9999999, "name": "Upcoming Game", "platforms": { "windows": true, "linux": false } }
            ]
        });
        let mut items = parse_steam_search(&search_json);
        assert!(items[0].price.is_none());
        let browse_json = json!({
            "response": {
                "store_items": [
                    { "appid": 1714040, "is_free": true, "release": { "steam_release_date": 1632488367 } },
                    { "appid": 9999999, "is_free": false, "release": { "is_coming_soon": true } }
                ]
            }
        });
        apply_steam_browse_metadata(&mut items, &browse_json);
        assert!(items[0].price.as_ref().is_some_and(|p| p.is_free && p.formatted == "Free"));
        assert!(!items[0].coming_soon);
        assert!(items[1].coming_soon);
        assert!(items[1].price.is_none());
    }

    #[test]
    fn merges_installed_library_entry_when_store_uses_regional_or_offer_id() {
        let mut installed_wot =
            catalog::entry("wargaming", "WOT.EU.PRODUCTION", "World of Tanks", vec![], "wargaming");
        installed_wot.in_library = true;
        installed_wot.client_os = vec![Os::Linux];
        installed_wot.launch = Some(catalog::url("Proton", "wot://launch".into()));
        let report: Report = serde_json::from_value(json!({
            "host_os": "linux",
            "games": [],
            "libraries": [],
            "volumes": [],
            "warnings": [],
            "owned_account": null,
            "catalog": [installed_wot],
        }))
        .unwrap();
        let mut candidate = catalog::entry(
            "wargaming",
            "WOT.NA.PRODUCTION",
            "World of Tanks",
            vec![],
            "store:wargaming",
        );
        candidate.in_library = false;
        candidate.store_page = Some(catalog::url(
            "Wargaming Game Center",
            "https://worldoftanks.com/en/game/".into(),
        ));
        merge_library_state(&mut candidate, &report);
        assert_eq!(candidate.key, "wargaming:WOT.EU.PRODUCTION");
        assert!(candidate.in_library);
        assert!(candidate.launch.is_some());
        assert!(candidate.store_page.is_some());
    }

    #[test]
    fn popularity_ranking_prefers_popular_games_over_unreviewed_substring_matches() {
        let ctx = empty_context(Os::Linux);
        let mk = |store: &str, id: &str, title: &str| {
            let game = catalog::entry(store, id, title, vec![], &format!("store:{store}"));
            StoreItem {
                eligibility: evaluate_eligibility(&game, false, true, false, false, None, &ctx),
                game,
                price: None,
                coming_soon: false,
                windows_supported: true,
                linux_native: false,
                owned_on_store: false,
                wishlisted: false,
                epic_namespace: None,
            }
        };
        let items = vec![
            mk("steam", "3482260", "GTA+"),
            mk("steam", "2300960", "GT and the Evil Factory"),
            mk("steam", "2762540", "Ultimate GTA Blaster"),
            mk("steam", "3240220", "Grand Theft Auto V Enhanced"),
            mk("epic_v2", "gtav-epic", "Grand Theft Auto V Enhanced"),
            mk("epic_v2", "vc-epic", "Grand Theft Auto: Vice City – The Definitive Edition"),
            mk("xbox", "9NL3WWNZLZZN", "Grand Theft Auto VI"),
        ];
        let signals = HashMap::from([
            (("steam".into(), "3240220".into()), (Some(243_745), 0)),
            (("steam".into(), "2300960".into()), (Some(0), 1)),
            (("steam".into(), "2762540".into()), (Some(0), 2)),
            (("steam".into(), "3482260".into()), (Some(0), 3)),
            (("epic_v2".into(), "GTAV-EPIC".into()), (None, 0)),
            (("epic_v2".into(), "VC-EPIC".into()), (None, 1)),
            (("xbox".into(), "9NL3WWNZLZZN".into()), (Some(87_645), 1)),
        ]);
        let mut listings = group_store_items(items, Os::Linux);
        rank_listings(&mut listings, &signals, "gta");
        let titles: Vec<&str> = listings.iter().map(|l| l.primary.title.as_str()).collect();
        assert_eq!(titles[0], "Grand Theft Auto V Enhanced");
        assert_eq!(titles[1], "Grand Theft Auto VI");
        assert_eq!(
            titles[2],
            "Grand Theft Auto: Vice City – The Definitive Edition"
        );
        assert!(titles[3..].contains(&"GTA+"));
        assert!(titles[3..].contains(&"GT and the Evil Factory"));
        assert!(titles[3..].contains(&"Ultimate GTA Blaster"));
    }

    #[test]
    fn steam_and_xbox_parsers_extract_popularity_counts() {
        let mut steam = parse_steam_search(&json!({
            "items": [{ "type": "app", "id": 3240220, "name": "Grand Theft Auto V Enhanced" }]
        }));
        apply_steam_browse_metadata(
            &mut steam,
            &json!({
                "response": {
                    "store_items": [{
                        "appid": 3240220,
                        "reviews": { "summary_filtered": { "review_count": 243745 } }
                    }]
                }
            }),
        );
        assert_eq!(steam[0].popularity, Some(243_745));

        let xbox = parse_xbox_products(
            &json!({
                "Products": [{
                    "ProductId": "9NL3WWNZLZZN",
                    "ProductKind": "Game",
                    "LocalizedProperties": [{ "ProductTitle": "Grand Theft Auto VI", "Images": [] }],
                    "MarketProperties": [{
                        "UsageData": [
                            { "AggregateTimeSpan": "7Days", "RatingCount": 120 },
                            { "AggregateTimeSpan": "AllTime", "RatingCount": 87645 }
                        ]
                    }]
                }]
            }),
            &["9NL3WWNZLZZN".into()],
        );
        assert_eq!(xbox.len(), 1);
        assert_eq!(xbox[0].popularity, Some(87_645));
    }

    #[test]
    fn discount_ranking_prioritizes_played_genre_hours_then_discount_amount() {
        let ctx = empty_context(Os::Linux);
        let mk_discount = |store: &str, id: &str, title: &str, pct: u8| {
            let mut game = catalog::entry(store, id, title, vec![], &format!("store:{store}"));
            game.in_library = false;
            StoreItem {
                eligibility: evaluate_eligibility(&game, false, true, false, false, None, &ctx),
                game,
                price: Some(StorePrice {
                    formatted: "$9.99".into(),
                    original: Some("$19.99".into()),
                    discount_percent: Some(pct),
                    is_free: false,
                }),
                coming_soon: false,
                windows_supported: true,
                linux_native: false,
                owned_on_store: false,
                wishlisted: false,
                epic_namespace: None,
            }
        };

        assert_eq!(
            collect_canonical_genres(["Action RPG", "Singleplayer", "Co-op"]),
            vec!["action", "rpg"]
        );
        assert_eq!(
            collect_canonical_genres(["Role Playing", "Role-Playing"]),
            vec!["rpg"]
        );
        assert_eq!(
            collect_canonical_genres(["First-Person Shooter"]),
            vec!["shooter"]
        );

        let items = vec![
            mk_discount("steam", "1", "Huge Sale Racing", 90),
            mk_discount("steam", "2", "Small Sale RPG", 20),
            mk_discount("epic_v2", "3", "Big Sale RPG", 75),
            mk_discount("xbox", "4", "Medium Sale Strategy", 60),
        ];
        let signals = HashMap::from([
            (("steam".into(), "1".into()), (Some(50_000), 0)),
            (("steam".into(), "2".into()), (Some(10_000), 1)),
            (("epic_v2".into(), "3".into()), (Some(10_000), 0)),
            (("xbox".into(), "4".into()), (Some(20_000), 0)),
        ]);
        let genres = HashMap::from([
            (("steam".into(), "1".into()), vec!["racing".into()]),
            (("steam".into(), "2".into()), vec!["rpg".into()]),
            (("epic_v2".into(), "3".into()), vec!["rpg".into()]),
            (("xbox".into(), "4".into()), vec!["strategy".into()]),
        ]);
        let user_genres = HashMap::from([
            ("rpg".into(), 6000_u64),
            ("strategy".into(), 1200_u64),
        ]);

        let mut listings = group_store_items(items, Os::Linux);
        rank_discount_listings(&mut listings, &genres, &user_genres, &signals);
        let titles: Vec<&str> = listings.iter().map(|l| l.primary.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "Big Sale RPG",
                "Small Sale RPG",
                "Medium Sale Strategy",
                "Huge Sale Racing",
            ]
        );
    }
}
