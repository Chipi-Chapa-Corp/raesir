use super::*;
use crate::model::Report;
use std::collections::BTreeSet;

pub(super) fn parse_steam_languages(raw: &str) -> Vec<LanguageSupport> {
    let main = raw.split("<br>").next().unwrap_or(raw);
    let mut languages = Vec::new();
    for part in main.split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let audio = trimmed.contains('*');
        let name = clean(trimmed).replace('*', "").trim().to_owned();
        if name.is_empty() || languages.iter().any(|l: &LanguageSupport| l.name == name) {
            continue;
        }
        languages.push(LanguageSupport {
            name,
            interface: true,
            audio,
            subtitles: true,
        });
    }
    languages
}

pub(super) fn parse_steam_categories(data: &Value) -> (Vec<String>, Option<String>) {
    let mut capabilities = Vec::new();
    let mut controller = match text(data, "controller_support").to_ascii_lowercase().as_str() {
        "full" => Some("Full controller support".into()),
        "partial" => Some("Partial controller support".into()),
        _ => None,
    };
    for cat in array(data, "categories") {
        let desc = text(cat, "description");
        if desc.is_empty() {
            continue;
        }
        let lower = desc.to_ascii_lowercase();
        if lower.contains("full controller") {
            controller = Some("Full controller support".into());
            continue;
        }
        if lower.contains("partial controller") && controller.is_none() {
            controller = Some("Partial controller support".into());
            continue;
        }
        if matches!(
            lower.as_str(),
            "single-player"
                | "multi-player"
                | "co-op"
                | "online co-op"
                | "lan co-op"
                | "shared/split screen co-op"
                | "shared/split screen"
                | "pvp"
                | "online pvp"
                | "cross-platform multiplayer"
                | "steam cloud"
                | "family sharing"
                | "hdr available"
                | "remote play together"
                | "steam workshop"
        ) && !capabilities.contains(&desc)
        {
            capabilities.push(desc);
        }
    }
    (capabilities, controller)
}

pub(super) fn parse_steam_disclosures(data: &Value) -> Vec<Disclosure> {
    let mut out = Vec::new();
    let drm = clean(&text(data, "drm_notice"));
    if !drm.is_empty() {
        out.push(Disclosure {
            kind: "DRM".into(),
            text: drm,
        });
    }
    let account = clean(&text(data, "ext_user_account_notice"));
    if !account.is_empty() {
        out.push(Disclosure {
            kind: "3rd-party account".into(),
            text: account,
        });
    }
    out
}

pub(super) fn parse_steam_dlc_ids(data: &Value) -> Vec<u32> {
    array(data, "dlc")
        .iter()
        .filter_map(|v| v.as_u64().and_then(|n| u32::try_from(n).ok()))
        .take(12)
        .collect()
}

pub(super) fn parse_xbox_attributes(product: &Value, out: &mut Details) {
    for attr in array(&product["Properties"], "Attributes") {
        let name = text(attr, "Name");
        if name.is_empty() {
            continue;
        }
        if let Some(label) = map_xbox_accessibility(&name) {
            if !out.accessibility.contains(&label) {
                out.accessibility.push(label);
            }
            continue;
        }
        if let Some(label) = map_xbox_capability(&name) {
            if label.contains("controller") {
                if out.controller_support.is_none() {
                    out.controller_support = Some(label);
                }
            } else if !out.capabilities.contains(&label) {
                out.capabilities.push(label);
            }
        }
    }
}

fn map_xbox_capability(name: &str) -> Option<String> {
    Some(
        match name {
            "XblOnlineCoop" => "Online Co-op",
            "XblLocalCoop" => "Local Co-op",
            "XblOnlineMultiPlayer" => "Online Multiplayer",
            "XblLocalMultiPlayer" => "Local Multiplayer",
            "XblCrossPlatformMultiPlayer" => "Cross-Platform Multiplayer",
            "XblCrossPlatformCoop" => "Cross-Platform Co-op",
            "CapabilityXboxEnhanced" | "Capability4k" => "4K Ultra HD",
            "CapabilityHDR" => "HDR",
            "XboxLiveCloudSaves" => "Cloud Saves",
            "PlayAnywhere" | "XPA" => "Xbox Play Anywhere",
            "SinglePlayer" => "Single-player",
            "ControllerSupport" | "FullControllerSupport" => "Full controller support",
            _ => return None,
        }
        .into(),
    )
}

fn map_xbox_accessibility(name: &str) -> Option<String> {
    let stripped = name.strip_prefix("Accessibility")?;
    let mut words = String::new();
    for ch in stripped.chars() {
        if ch.is_uppercase() && !words.is_empty() {
            words.push(' ');
        }
        words.push(ch);
    }
    (!words.is_empty()).then_some(words)
}

pub(super) fn enrich_extras(
    client: &Client,
    game: &LibraryGame,
    details: &mut Details,
    steam_id: Option<&str>,
    dlc_ids: &[u32],
    report: Option<&Report>,
) {
    let owned_steam: BTreeSet<u32> = report
        .map(|r| {
            r.catalog
                .iter()
                .filter(|g| g.store == "steam" && g.in_library)
                .filter_map(|g| g.id.parse::<u32>().ok())
                .collect()
        })
        .unwrap_or_default();
    let friends_list: Vec<(String, String)> = report
        .filter(|_| steam_id.is_some())
        .map(crate::steam::userdata::friends)
        .unwrap_or_default();
    let need_opencritic = details.opencritic.is_none();
    let title = game.title.clone();

    let (players, news, browse, store_html, community, opencritic, friend_reviews) =
        std::thread::scope(|scope| {
            let players = scope.spawn(|| steam_id.and_then(|id| fetch_steam_live_players(client, id)));
            let news = scope.spawn(|| {
                steam_id
                    .map(|id| fetch_steam_news(client, id))
                    .unwrap_or_default()
            });
            let browse = scope.spawn(|| {
                steam_id.and_then(|id| {
                    fetch_steam_browse_and_dlcs(client, id, dlc_ids, &owned_steam)
                })
            });
            let store_html =
                scope.spawn(|| steam_id.and_then(|id| fetch_steam_store_page_extras(client, id)));
            let community = scope.spawn(|| {
                steam_id
                    .map(|id| fetch_steam_community(client, id))
                    .unwrap_or_default()
            });
            let opencritic = scope.spawn(|| {
                need_opencritic
                    .then(|| fetch_opencritic_by_title(client, &title))
                    .flatten()
            });
            let friend_reviews = scope.spawn(|| {
                steam_id
                    .filter(|_| !friends_list.is_empty())
                    .map(|id| fetch_steam_friend_reviews(client, id, &friends_list))
                    .unwrap_or_default()
            });
            (
                players.join().ok().flatten(),
                news.join().unwrap_or_default(),
                browse.join().ok().flatten(),
                store_html.join().ok().flatten(),
                community.join().unwrap_or_default(),
                opencritic.join().ok().flatten(),
                friend_reviews.join().unwrap_or_default(),
            )
        });

    if let Some(count) = players {
        details.current_players = Some(count);
    }
    if !news.is_empty() {
        details.news = news;
    }
    if let Some(browse) = browse {
        if details.dlcs.is_empty() {
            details.dlcs = browse.dlcs;
        }
        for acc in browse.accessibility {
            if !details.accessibility.contains(&acc) {
                details.accessibility.push(acc);
            }
        }
    }
    if let Some(extra) = store_html {
        if details.tags.is_empty() {
            details.tags = extra.tags;
        }
        for acc in extra.accessibility {
            if !details.accessibility.contains(&acc) {
                details.accessibility.push(acc);
            }
        }
        for disc in extra.disclosures {
            if !details.disclosures.iter().any(|d| d.kind == disc.kind) {
                details.disclosures.push(disc);
            }
        }
    }
    if !community.is_empty() {
        details.community = community;
    }
    if details.opencritic.is_none() {
        details.opencritic = opencritic;
    }
    if !friend_reviews.is_empty() {
        details.friend_reviews = friend_reviews;
    }
}

fn fetch_steam_live_players(client: &Client, appid: &str) -> Option<u64> {
    let value = get_json(
        client,
        &format!(
            "https://api.steampowered.com/ISteamUserStats/GetNumberOfCurrentPlayers/v1/?appid={appid}"
        ),
    )
    .ok()?;
    let response = &value["response"];
    (response["result"].as_u64() == Some(1))
        .then(|| response["player_count"].as_u64())
        .flatten()
        .filter(|&n| n > 0)
}

fn fetch_steam_news(client: &Client, appid: &str) -> Vec<NewsItem> {
    let Ok(value) = get_json(
        client,
        &format!(
            "https://api.steampowered.com/ISteamNews/GetNewsForApp/v2/?appid={appid}&count=8&maxlength=280"
        ),
    ) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in array(&value["appnews"], "newsitems") {
        let title = text(entry, "title");
        let url = text(entry, "url");
        if title.is_empty() || !safe_url(&url) {
            continue;
        }
        let date = entry["date"]
            .as_u64()
            .map(|d| display_date(&d.to_string()))
            .unwrap_or_default();
        let source = text(entry, "feedlabel");
        let summary = strip_news_markup(&text(entry, "contents"));
        items.push(NewsItem {
            title,
            date,
            source,
            summary,
            url,
        });
    }
    items
}

fn strip_news_markup(raw: &str) -> String {
    let cleaned = clean(raw);
    let mut out = String::with_capacity(cleaned.len());
    let mut in_bracket = false;
    for ch in cleaned.chars() {
        match ch {
            '[' => in_bracket = true,
            ']' if in_bracket => in_bracket = false,
            _ if !in_bracket => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

struct BrowseExtras {
    dlcs: Vec<DlcItem>,
    accessibility: Vec<String>,
}

fn fetch_steam_browse_and_dlcs(
    client: &Client,
    appid: &str,
    dlc_ids: &[u32],
    owned_steam: &BTreeSet<u32>,
) -> Option<BrowseExtras> {
    let mut ids = Vec::new();
    if let Ok(main_id) = appid.parse::<u32>() {
        ids.push(json!({ "appid": main_id }));
    }
    for &id in dlc_ids.iter().take(12) {
        ids.push(json!({ "appid": id }));
    }
    if ids.is_empty() {
        return None;
    }
    let payload = json!({
        "ids": ids,
        "context": { "language": "english", "country_code": "US", "steam_realm": 1 },
        "data_request": {
            "include_basic_info": true,
            "include_release": false,
            "include_platforms": false
        }
    });
    let encoded = crate::catalog::encode(&payload.to_string());
    let url = format!(
        "https://api.steampowered.com/IStoreBrowseService/GetItems/v1/?input_json={encoded}"
    );
    let value = get_json(client, &url).ok()?;
    let mut dlcs = Vec::new();
    let mut accessibility = Vec::new();
    let main_num = appid.parse::<u64>().ok();
    for item in array(&value["response"], "store_items") {
        let Some(item_id) = item["appid"].as_u64() else {
            continue;
        };
        if Some(item_id) == main_num {
            for cat in array(&item["categories"], "supported_player_categoryids") {
                if let Some(label) = steam_accessibility_category(cat.as_u64().unwrap_or(0)) {
                    accessibility.push(label.into());
                }
            }
            continue;
        }
        let name = text(item, "name");
        if name.is_empty() {
            continue;
        }
        let price = if item["is_free"].as_bool().unwrap_or(false) {
            Some("Free".into())
        } else {
            let formatted = text(&item["best_purchase_option"], "formatted_final_price");
            (!formatted.is_empty()).then_some(formatted)
        };
        let owned = u32::try_from(item_id).is_ok_and(|id| owned_steam.contains(&id));
        dlcs.push(DlcItem {
            id: item_id.to_string(),
            name,
            price,
            owned,
            url: Some(format!("https://store.steampowered.com/app/{item_id}/")),
        });
    }
    Some(BrowseExtras {
        dlcs,
        accessibility,
    })
}

fn steam_accessibility_category(id: u64) -> Option<&'static str> {
    Some(match id {
        64 => "Adjustable text size",
        65 => "Subtitle options",
        66 => "Color alternatives",
        67 => "Camera comfort",
        68 => "Custom volume controls",
        69 => "Stereo sound",
        70 => "Surround sound",
        71 => "Narrated game menus",
        72 => "Chat speech-to-text",
        73 => "Chat text-to-speech",
        74 => "Playable without timed input",
        75 => "Keyboard only option",
        76 => "Mouse only option",
        77 => "Touch only option",
        78 => "Adjustable difficulty",
        79 => "Save anytime",
        _ => return None,
    })
}

struct StorePageExtras {
    tags: Vec<String>,
    accessibility: Vec<String>,
    disclosures: Vec<Disclosure>,
}

fn fetch_steam_store_page_extras(client: &Client, appid: &str) -> Option<StorePageExtras> {
    let url = format!("https://store.steampowered.com/app/{appid}/?l=english&cc=us");
    let request = client
        .get(&url)
        .header("Cookie", "birthtime=568022401; lastagecheckage=1-January-1988; wants_mature_content=1")
        .timeout(Duration::from_secs(10));
    let bytes = response(request).ok()?;
    let html = String::from_utf8(bytes).ok()?;
    Some(parse_steam_store_html(&html))
}

fn parse_steam_store_html(html: &str) -> StorePageExtras {
    let doc = Html::parse_document(html);
    let mut tags = Vec::new();
    for node in doc.select(&selector("a.app_tag")) {
        let tag = node
            .text()
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !tag.is_empty() && tag != "+" && !tags.contains(&tag) {
            tags.push(tag);
            if tags.len() >= 10 {
                break;
            }
        }
    }
    let mut accessibility = Vec::new();
    for node in doc.select(&selector(".game_area_features_list_ctn .label")) {
        let text = node
            .text()
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if is_accessibility_label(&text) && !accessibility.contains(&text) {
            accessibility.push(text);
        }
    }
    let mut disclosures = Vec::new();
    for node in doc.select(&selector(".DRM_notice")) {
        let text = node
            .text()
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if text.is_empty() {
            continue;
        }
        let lower = text.to_ascii_lowercase();
        let kind = if lower.contains("anti-cheat") || lower.contains("anticheat") || lower.contains("kernel") {
            "Anti-cheat"
        } else if lower.contains("3rd-party account") || lower.contains("requires 3rd-party") {
            "3rd-party account"
        } else {
            "DRM"
        };
        if !disclosures.iter().any(|d: &Disclosure| d.kind == kind) {
            disclosures.push(Disclosure {
                kind: kind.into(),
                text,
            });
        }
    }
    if let Some(ai_block) = doc
        .select(&selector("#ai_content_disclosure, .ai_content_disclosure"))
        .next()
    {
        let text = ai_block
            .text()
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !text.is_empty() {
            disclosures.push(Disclosure {
                kind: "AI content".into(),
                text,
            });
        }
    }
    StorePageExtras {
        tags,
        accessibility,
        disclosures,
    }
}

fn is_accessibility_label(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("subtitle")
        || lower.contains("color alternative")
        || lower.contains("camera comfort")
        || lower.contains("volume control")
        || lower.contains("adjustable difficulty")
        || lower.contains("adjustable text")
        || lower.contains("narrated")
        || lower.contains("save anytime")
        || lower.contains("timed input")
        || lower.contains("speech-to-text")
        || lower.contains("text-to-speech")
}

fn fetch_steam_community(client: &Client, appid: &str) -> Vec<CommunityItem> {
    let mut items = Vec::new();
    let guides_url = format!(
        "https://steamcommunity.com/app/{appid}/guides/?browsesort=toprated&browsefilter=toprated&p=1"
    );
    if let Ok(html) = get_html(client, &guides_url) {
        items.extend(parse_steam_guides_html(&html));
    }
    let disc_url = format!("https://steamcommunity.com/app/{appid}/discussions/");
    if let Ok(html) = get_html(client, &disc_url) {
        items.extend(parse_steam_discussions_html(&html));
    }
    items
}

fn parse_steam_guides_html(html: &str) -> Vec<CommunityItem> {
    let doc = Html::parse_document(html);
    let mut out = Vec::new();
    for item in doc.select(&selector(".workshopItemCollection")) {
        let title = item
            .select(&selector(".workshopItemTitle"))
            .next()
            .map(|n| collapse_whitespace(&n.text().collect::<String>()))
            .unwrap_or_default();
        let url = item
            .value()
            .attr("href")
            .or_else(|| {
                item.select(&selector("a"))
                    .next()
                    .and_then(|a| a.value().attr("href"))
            })
            .unwrap_or("")
            .to_owned();
        if title.is_empty() || !safe_url(&url) {
            continue;
        }
        let author = item
            .select(&selector(".workshopItemAuthorName"))
            .next()
            .map(|n| collapse_whitespace(&n.text().collect::<String>()))
            .unwrap_or_default();
        out.push(CommunityItem {
            kind: "Guide".into(),
            title,
            meta: if author.is_empty() {
                "Steam Guide".into()
            } else {
                format!("Guide · {author}")
            },
            url,
        });
        if out.len() >= 5 {
            break;
        }
    }
    out
}

fn parse_steam_discussions_html(html: &str) -> Vec<CommunityItem> {
    let doc = Html::parse_document(html);
    let mut out = Vec::new();
    for row in doc.select(&selector(".forum_topic")) {
        let title = row
            .select(&selector(".forum_topic_name"))
            .next()
            .map(|n| collapse_whitespace(&n.text().collect::<String>()))
            .unwrap_or_default();
        let url = row
            .select(&selector("a.forum_topic_overlay"))
            .next()
            .and_then(|a| a.value().attr("href"))
            .unwrap_or("")
            .to_owned();
        if title.is_empty() || !safe_url(&url) {
            continue;
        }
        let replies = row
            .select(&selector(".forum_topic_reply_count"))
            .next()
            .map(|n| collapse_whitespace(&n.text().collect::<String>()))
            .unwrap_or_default();
        out.push(CommunityItem {
            kind: "Discussion".into(),
            title,
            meta: if replies.is_empty() {
                "Discussion".into()
            } else {
                format!("Discussion · {replies} replies")
            },
            url,
        });
        if out.len() >= 4 {
            break;
        }
    }
    out
}

pub(super) fn fetch_epic_polls_and_opencritic(
    client: &Client,
    namespace: &str,
    out: &mut Details,
) {
    if namespace.is_empty() {
        return;
    }
    let query = format!(
        "query {{ RatingsPolls {{ getProductResult(sandboxId:{},locale:\"en-US\") {{ averageRating pollResult {{ id localizations {{ text }} }} }} }} }}",
        json!(namespace)
    );
    if let Ok(v) = post_json(
        client,
        "https://store.epicgames.com/graphql",
        json!({ "query": query }),
    ) {
        let res = &v["data"]["RatingsPolls"]["getProductResult"];
        if let Some(score) = res["averageRating"].as_f64().filter(|&s| s > 0.) {
            out.scores.push(format!("Epic players {score:.1}/5"));
        }
        for poll in array(res, "pollResult") {
            let label = text(&poll["localizations"], "text");
            if !label.is_empty() && !out.poll_tags.contains(&label) {
                out.poll_tags.push(label);
            }
        }
    }
}

fn fetch_opencritic_by_title(client: &Client, title: &str) -> Option<OpenCritic> {
    let encoded = crate::catalog::encode(title);
    let search_url = format!("https://api.opencritic.com/api/game/search?criteria={encoded}");
    let results = get_json(client, &search_url).ok()?;
    let target = normalize_title(title);
    let matched = results.as_array()?.iter().find(|entry| {
        let name = text(entry, "name");
        let dist = entry["dist"].as_f64().unwrap_or(1.0);
        dist < 0.25 || normalize_title(&name) == target
    })?;
    let id = matched["id"].as_u64()?;
    let game_url = format!("https://api.opencritic.com/api/game/{id}");
    let data = get_json(client, &game_url).ok()?;
    let score = data["topCriticScore"]
        .as_f64()
        .filter(|&s| s > 0.)
        .map(|s| s.round() as u32)?;
    let tier = text(&data, "tier");
    let percent_recommended = data["percentRecommended"]
        .as_f64()
        .filter(|&p| p >= 0.)
        .map(|p| p.round() as u32);
    let url = data["url"]
        .as_str()
        .filter(|u| safe_url(u))
        .map(str::to_owned)
        .or_else(|| Some(format!("https://opencritic.com/game/{id}/-")));
    Some(OpenCritic {
        score,
        tier,
        percent_recommended,
        url,
    })
}

fn fetch_steam_friend_reviews(
    client: &Client,
    appid: &str,
    friends: &[(String, String)],
) -> Vec<Review> {
    let mut found = Vec::new();
    let sample: Vec<&(String, String)> = friends.iter().take(12).collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = sample
            .into_iter()
            .map(|(steam_id, name)| {
                scope.spawn(move || fetch_one_friend_review(client, appid, steam_id, name))
            })
            .collect();
        for handle in handles {
            if let Ok(Some(review)) = handle.join() {
                found.push(review);
            }
        }
    });
    found
}

fn normalize_title(title: &str) -> String {
    title
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn fetch_one_friend_review(
    client: &Client,
    appid: &str,
    steam_id: &str,
    fallback_name: &str,
) -> Option<Review> {
    let url = format!("https://steamcommunity.com/profiles/{steam_id}/recommended/{appid}/?l=english");
    let bytes = response(client.get(&url).timeout(Duration::from_secs(6))).ok()?;
    let html = String::from_utf8(bytes).ok()?;
    parse_friend_review_html(&html, steam_id, fallback_name)
}

pub(super) fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn normalize_friend_review_date(raw: &str) -> String {
    let collapsed = collapse_whitespace(raw);
    let rest = collapsed
        .strip_prefix("Posted:")
        .or_else(|| collapsed.strip_prefix("Posted "))
        .unwrap_or(&collapsed)
        .trim();
    if let Some((posted, updated)) = rest.split_once("Updated:") {
        let posted = posted.trim().trim_end_matches('·').trim();
        let updated = updated.trim();
        match (posted.is_empty(), updated.is_empty()) {
            (false, false) => format!("{posted} · Updated {updated}"),
            (false, true) => posted.to_owned(),
            (true, false) => format!("Updated {updated}"),
            (true, true) => String::new(),
        }
    } else {
        rest.to_owned()
    }
}

fn number_before(text: &str, marker: &str) -> Option<f64> {
    let prefix = text.split_once(marker)?.0;
    prefix
        .split_whitespace()
        .last()?
        .trim_start_matches('(')
        .replace(',', "")
        .parse::<f64>()
        .ok()
}

fn parse_playtime(raw: &str) -> (Option<f64>, Option<f64>) {
    let text = collapse_whitespace(raw);
    let hours = number_before(&text, "hrs on record").or_else(|| {
        text.split_whitespace()
            .next()
            .and_then(|num| num.replace(',', "").parse::<f64>().ok())
    });
    let hours_at_review = number_before(&text, "hrs at review time");
    (hours, hours_at_review)
}

fn parse_friend_review_html(html: &str, steam_id: &str, fallback_name: &str) -> Option<Review> {
    let doc = Html::parse_document(html);
    let rating_raw = doc
        .select(&selector(".ratingSummary"))
        .next()
        .map(|n| collapse_whitespace(&n.text().collect::<String>()))?;
    if rating_raw.is_empty() {
        return None;
    }
    let body = doc
        .select(&selector("#ReviewText"))
        .next()
        .map(|n| clean(&n.inner_html()))
        .unwrap_or_default();
    if body.is_empty() {
        return None;
    }
    let author = doc
        .select(&selector(".profile_small_header_name a, .persona_name_text_content"))
        .next()
        .map(|n| collapse_whitespace(&n.text().collect::<String>()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if fallback_name.is_empty() {
                "Steam friend".into()
            } else {
                collapse_whitespace(fallback_name)
            }
        });
    let date = doc
        .select(&selector(".recommendation_date"))
        .next()
        .map(|n| normalize_friend_review_date(&n.text().collect::<String>()))
        .unwrap_or_default();
    let (hours, hours_at_review) = doc
        .select(&selector(".playTime"))
        .next()
        .map(|n| parse_playtime(&n.text().collect::<String>()))
        .unwrap_or((None, None));
    Some(Review {
        id: format!("friend-{steam_id}"),
        steam_id: steam_id.into(),
        author,
        text: body,
        rating: rating_raw,
        date,
        hours,
        hours_at_review,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steam_languages_with_audio_markers() {
        let raw = "English<strong>*</strong>, French, Japanese<strong>*</strong><br><strong>*</strong>languages with full audio support";
        let langs = parse_steam_languages(raw);
        assert_eq!(langs.len(), 3);
        assert_eq!(langs[0].name, "English");
        assert!(langs[0].audio);
        assert_eq!(langs[1].name, "French");
        assert!(!langs[1].audio);
        assert_eq!(langs[2].name, "Japanese");
        assert!(langs[2].audio);
    }

    #[test]
    fn parses_steam_store_tags_and_disclosures() {
        let html = r#"
            <html><body>
                <a class="app_tag"> Souls-like </a>
                <a class="app_tag"> Open World </a>
                <div class="DRM_notice">Incorporates 3rd-party DRM: Denuvo Anti-tamper</div>
                <div class="DRM_notice">Uses kernel-level anti-cheat: Easy Anti-Cheat</div>
                <div id="ai_content_disclosure">AI Generated Content Disclosure: Voice placeholders</div>
            </body></html>
        "#;
        let extras = parse_steam_store_html(html);
        assert_eq!(extras.tags, vec!["Souls-like", "Open World"]);
        assert_eq!(extras.disclosures.len(), 3);
        assert_eq!(extras.disclosures[0].kind, "DRM");
        assert_eq!(extras.disclosures[1].kind, "Anti-cheat");
        assert_eq!(extras.disclosures[2].kind, "AI content");
    }

    #[test]
    fn parses_public_friend_review_html() {
        let html = r##"
            <html><body>
                <span class="profile_small_header_name"><a href="#">Alex</a></span>
                <div class="ratingSummary">Recommended</div>
                <div class="playTime">184.5 hrs on record</div>
                <div class="recommendation_date">Posted: March 14, 2025</div>
                <div id="ReviewText">Incredible world design.<br>10/10 exploration.</div>
            </body></html>
        "##;
        let review = parse_friend_review_html(html, "76561198000000001", "Fallback").unwrap();
        assert_eq!(review.author, "Alex");
        assert_eq!(review.rating, "Recommended");
        assert_eq!(review.hours, Some(184.5));
        assert_eq!(review.date, "March 14, 2025");
        assert!(review.text.contains("Incredible world design."));
    }

    #[test]
    fn normalizes_updated_friend_review_dates_and_total_playtime() {
        let html = r##"
            <html><body>
                <span class="profile_small_header_name"><a href="#">Delete System32</a></span>
                <div class="ratingSummary">Recommended</div>
                <div class="playTime">
                    0.6 hrs last two weeks / 1,776.1 hrs on record
                    (54.2 hrs at review time)
                </div>
                <div class="recommendation_date">
                    Posted: 26 Oct, 2024 @ 12:50pm
                    					
                    					Updated: 27 Nov, 2024 @ 10:59pm
                </div>
                <div id="ReviewText">Fun with friends.</div>
            </body></html>
        "##;
        let review = parse_friend_review_html(html, "76561198000000002", "Fallback").unwrap();
        assert_eq!(
            review.date,
            "26 Oct, 2024 @ 12:50pm · Updated 27 Nov, 2024 @ 10:59pm"
        );
        assert!(!review.date.contains('\t'));
        assert!(!review.date.contains('\n'));
        assert_eq!(
            normalize_friend_review_date(&review.date),
            "26 Oct, 2024 @ 12:50pm · Updated 27 Nov, 2024 @ 10:59pm"
        );
        assert_eq!(review.hours, Some(1776.1));
        assert_eq!(review.hours_at_review, Some(54.2));
    }
}
