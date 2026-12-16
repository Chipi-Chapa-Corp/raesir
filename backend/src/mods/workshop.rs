use super::*;
use scraper::{Html, Selector};
use serde_json::Value;

const SOURCE: &str = "Steam Workshop";

pub fn can_manage(game: &LibraryGame) -> bool {
    check_manage(game).is_ok()
}

pub fn check_manage(game: &LibraryGame) -> Result<(), &'static str> {
    management_target(game).map(|_| ())
}

fn management_target(game: &LibraryGame) -> Result<(u32, PathBuf, PathBuf), &'static str> {
    if !cfg!(all(any(target_os = "linux", windows), target_arch = "x86_64")) {
        return Err("Manage Workshop items in Steam on this device.");
    }
    let app = game
        .id
        .parse::<u32>()
        .ok()
        .filter(|_| game.store == "steam")
        .ok_or("Workshop requires the Steam edition.")?;
    let (root, game_dir) =
        steam_target_for_game(game).ok_or("Install the game through Steam first.")?;
    Ok((app, root, game_dir))
}

fn steam_target_for_game(game: &LibraryGame) -> Option<(PathBuf, PathBuf)> {
    game.installations
        .iter()
        .filter(|i| {
            i.os == crate::model::Os::host() && matches!(i.state.as_str(), "installed" | "external")
        })
        .find_map(|i| {
            crate::runtime::steam_client_root(Path::new(&i.library))
                .map(|root| (root, PathBuf::from(&i.path)))
        })
}

fn steamapps_dir(library: &Path) -> PathBuf {
    if library
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("steamapps"))
    {
        library.to_path_buf()
    } else {
        library.join("steamapps")
    }
}

fn parse_appworkshop_acf(text: &str) -> Vec<u64> {
    let Ok(root) = crate::vdf::parse(text) else {
        return Vec::new();
    };
    let app = root.get("AppWorkshop").unwrap_or(&root);
    let mut ids = std::collections::BTreeSet::new();
    if let Some(installed) = app.get("WorkshopItemsInstalled").and_then(|v| v.entries()) {
        for (key, _) in installed {
            if let Ok(id) = key.parse::<u64>()
                && id > 0
            {
                ids.insert(id);
            }
        }
    }
    if let Some(details) = app.get("WorkshopItemDetails").and_then(|v| v.entries()) {
        for (key, entry) in details {
            if let Ok(id) = key.parse::<u64>()
                && id > 0
                && entry
                    .field("subscribedby")
                    .is_some_and(|s| !s.is_empty() && s != "0")
            {
                ids.insert(id);
            }
        }
    }
    ids.into_iter().collect()
}

impl Manager {
    pub fn workshop_installed(&self, game: &LibraryGame) -> Vec<u64> {
        let Some(appid) = game
            .id
            .parse::<u32>()
            .ok()
            .filter(|_| game.store == "steam")
        else {
            return Vec::new();
        };
        let mut ids = std::collections::BTreeSet::new();
        for install in game.installations.iter().filter(|i| {
            i.os == crate::model::Os::host() && matches!(i.state.as_str(), "installed" | "external")
        }) {
            let acf = steamapps_dir(Path::new(&install.library))
                .join("workshop")
                .join(format!("appworkshop_{appid}.acf"));
            if let Ok(text) = fs::read_to_string(&acf) {
                ids.extend(parse_appworkshop_acf(&text));
            }
        }
        ids.into_iter().collect()
    }

    pub fn workshop_change(
        &self,
        game: &LibraryGame,
        package: &str,
        subscribe: bool,
    ) -> Result<Vec<u64>, String> {
        install::changes_allowed()?;
        let (appid, root, game_dir) = management_target(game)?;
        let item = package
            .strip_prefix("workshop:")
            .and_then(|id| id.parse::<u64>().ok())
            .filter(|&id| id > 0)
            .ok_or("Invalid Steam Workshop item")?;
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        crate::client_control::ensure_steam_ready(&root, appid, &game_dir)?;
        steam::workshop_subscribe(&root, appid, item, subscribe).map_err(String::from)?;
        let mut ids: std::collections::BTreeSet<u64> =
            self.workshop_installed(game).into_iter().collect();
        if subscribe {
            ids.insert(item);
        } else {
            ids.remove(&item);
        }
        Ok(ids.into_iter().collect())
    }
    pub fn workshop_page(
        &self,
        game: &LibraryGame,
        query: &str,
        page: u32,
        order: CatalogOrder,
        refresh: bool,
    ) -> Result<CatalogPage, String> {
        let Some(app) = game
            .id
            .parse::<u64>()
            .ok()
            .filter(|_| game.store == "steam")
        else {
            return Ok(CatalogPage::default());
        };
        let sort = match order {
            CatalogOrder::Downloads => "totaluniquesubscribers",
            CatalogOrder::Trending => "trend",
            CatalogOrder::All if !query.is_empty() => "trend",
            CatalogOrder::All => "mostrecent",
        };
        let url = format!(
            "https://steamcommunity.com/workshop/browse/?appid={app}&section=readytouseitems&browsesort={sort}&p={page}&searchtext={}&l=english",
            crate::catalog::encode(query)
        );
        let fetch = || {
            if crate::http::network_disabled() {
                return Err("Mod networking is disabled".into());
            }
            let http = providers::http()?;
            retry_catalog(
                || {
                    let response = http
                        .get(&url)
                        .timeout(Duration::from_secs(10))
                        .send()
                        .map_err(|error| error.to_string())?;
                    if response.status() == reqwest::StatusCode::FORBIDDEN {
                        return Err("Steam denied access to the Workshop catalog (403).".into());
                    }
                    let response = response
                        .error_for_status()
                        .map_err(|error| error.to_string())?;
                    // Steam sends games without a Workshop to the global Workshop page.
                    if response.url().path().trim_end_matches('/') != "/workshop/browse"
                        || !response
                            .url()
                            .query_pairs()
                            .any(|(key, value)| key == "appid" && value == app.to_string())
                    {
                        return Ok(Value::Null);
                    }
                    const LIMIT: u64 = 8 * 1024 * 1024;
                    let body = crate::util::read_limited_text(response, LIMIT)
                        .map_err(|error| error.to_string())?
                        .ok_or("Steam Workshop response is too large")?;
                    workshop_results(&body, page)
                },
                std::thread::sleep,
            )
        };
        let data = if query.is_empty() && page == 1 {
            self.provider_json_inner(&url, refresh, true, fetch)?
        } else {
            fetch()?
        };
        if data.is_null() {
            return Ok(CatalogPage::default());
        }
        let packages = data["results"]
            .as_array()
            .ok_or("Invalid Steam Workshop results")?
            .iter()
            .filter_map(|row| package(row, app))
            .collect();
        let next = data["total_pages"]
            .as_u64()
            .filter(|&total| total > u64::from(page))
            .map(|_| page + 1);
        Ok(CatalogPage {
            packages,
            next,
            ..Default::default()
        })
    }
}

fn retry_catalog(
    mut fetch: impl FnMut() -> Result<Value, String>,
    mut wait: impl FnMut(Duration),
) -> Result<Value, String> {
    for delay in [1, 2, 3] {
        match fetch() {
            Ok(page) => return Ok(page),
            Err(_) => wait(Duration::from_secs(delay)),
        }
    }
    fetch()
}

fn workshop_results(html: &str, page: u32) -> Result<Value, String> {
    let doc = Html::parse_document(html);
    let selector = Selector::parse("script#valve-ssr-data").expect("valid Steam selector");
    let Some(script) = doc.select(&selector).next() else {
        return Err("Steam Workshop did not return a catalog".into());
    };
    let ssr: Value =
        serde_json::from_str(&script.inner_html()).map_err(|error| error.to_string())?;
    let query_data = ssr["renderContext"]["queryData"]
        .as_str()
        .ok_or("Missing Workshop page data")?;
    let queries: Value = serde_json::from_str(query_data).map_err(|error| error.to_string())?;
    queries["queries"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|query| &query["state"]["data"])
        .find(|data| data["current_page"] == page && data["results"].is_array())
        .cloned()
        .ok_or_else(|| "Steam Workshop did not return this page of results".into())
}

fn package(row: &Value, app: u64) -> Option<Package> {
    if row["consumer_appid"].as_u64() != Some(app) {
        return None;
    }
    let id = row["publishedfileid"].as_str()?.parse::<u64>().ok()?;
    let icon = row["preview_url"]
        .as_str()
        .and_then(|image| reqwest::Url::parse(image).ok())
        .filter(|url| {
            url.scheme() == "https"
                && matches!(
                    url.host_str(),
                    Some("images.steamusercontent.com" | "steamuserimages-a.akamaihd.net")
                )
        })
        .map_or_else(String::new, |url| url.to_string());
    let categories = row["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            entry["display_name"]
                .as_str()
                .or_else(|| entry["tag"].as_str())
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .map(str::to_owned)
        })
        .collect();
    Some(Package {
        id: format!("workshop:{id}"),
        name: row["title"].as_str()?.into(),
        owner: String::new(),
        description: row["short_description"].as_str().unwrap_or_default().into(),
        version: String::new(),
        page: format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}"),
        icon,
        downloads: row["subscriptions"].as_u64().unwrap_or_default(),
        deprecated: false,
        categories,
        source: SOURCE.into(),
    })
}

impl Manager {
    pub(super) fn workshop_details(
        &self,
        game: &LibraryGame,
        id: &str,
    ) -> Result<crate::details::Details, String> {
        let id = id
            .strip_prefix("workshop:")
            .and_then(|id| id.parse::<u64>().ok())
            .filter(|_| game.store == "steam")
            .ok_or("Invalid Workshop item")?;
        let app = game.id.parse::<u64>().map_err(|_| "Invalid Steam app ID")?;
        let page = format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}");
        let url = format!("{page}&l=english");
        let html_result = self.provider_json_inner(&url, false, true, || {
            providers::html(&url).map(Value::String)
        });
        let html = match html_result {
            Ok(value) => value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| "Invalid Workshop item page".to_owned()),
            Err(error) => Err(error),
        };
        let mut details = match html {
            Ok(html) => match workshop_detail_page(&html, &page, app, id) {
                Ok(mut details) => {
                    if html.contains("detailsStatNumChangeNotes") {
                        let url = format!(
                            "https://steamcommunity.com/sharedfiles/filedetails/changelog/{id}?l=english"
                        );
                        let logs = self.provider_json_inner(&url, false, true, || {
                            providers::html(&url).map(Value::String)
                        });
                        if let Some(html) = logs.as_ref().ok().and_then(Value::as_str) {
                            details.mod_metadata.as_mut().unwrap().changelog =
                                workshop_changelog(html);
                        }
                    }
                    details
                }
                Err(_) => self.workshop_details_from_api(app, id, &page)?,
            },
            Err(error) => self.workshop_details_from_api(app, id, &page).map_err(|_| {
                if error.contains("429") {
                    "Steam Workshop is temporarily rate-limiting requests. Try again shortly."
                        .to_owned()
                } else {
                    "Steam Workshop details are temporarily unavailable.".to_owned()
                }
            })?,
        };
        if let Some(meta) = details.mod_metadata.as_mut() {
            self.fill_workshop_covers(&mut meta.compatibility);
        }
        Ok(details)
    }

    fn workshop_details_from_api(
        &self,
        app: u64,
        id: u64,
        page: &str,
    ) -> Result<crate::details::Details, String> {
        let cache_key = format!("workshop-api-details:{id}");
        let value = self.provider_json_inner(&cache_key, false, true, || {
            let params = [
                ("itemcount", "1".to_owned()),
                ("publishedfileids[0]", id.to_string()),
            ];
            providers::read_json(|| {
                Ok(providers::http()?
                    .post("https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/")
                    .form(&params)
                    .timeout(Duration::from_secs(8)))
            })
        })?;
        workshop_detail_api(&value, page, app, id)
    }

    fn fill_workshop_covers(&self, groups: &mut [crate::details::ModCompatibilityGroup]) {
        let mut ids = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for group in groups.iter() {
            for item in &group.items {
                if item.cover.is_none()
                    && let Some(wid) = item
                        .mod_id
                        .as_deref()
                        .and_then(|id| id.strip_prefix("workshop:"))
                        .and_then(|id| id.parse::<u64>().ok())
                    && seen.insert(wid)
                {
                    ids.push(wid);
                }
            }
        }
        if ids.is_empty() {
            return;
        }
        ids.sort_unstable();
        let cache_key = format!(
            "workshop-covers:{}",
            ids.iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",")
        );
        let Ok(value) = self.provider_json_inner(&cache_key, false, true, || {
            let mut params = Vec::with_capacity(ids.len() + 1);
            params.push(("itemcount".to_owned(), ids.len().to_string()));
            for (idx, id) in ids.iter().enumerate() {
                params.push((format!("publishedfileids[{idx}]"), id.to_string()));
            }
            providers::read_json(|| {
                Ok(providers::http()?
                    .post("https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/")
                    .form(&params)
                    .timeout(Duration::from_secs(6)))
            })
        }) else {
            return;
        };
        let covers: std::collections::HashMap<String, String> = value["response"]
            ["publishedfiledetails"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let id = entry["publishedfileid"].as_str()?;
                let cover = item_image(entry["preview_url"].as_str()?)?;
                Some((format!("workshop:{id}"), cover))
            })
            .collect();
        for group in groups {
            for item in &mut group.items {
                if item.cover.is_none()
                    && let Some(mod_id) = item.mod_id.as_deref()
                    && let Some(cover) = covers.get(mod_id)
                {
                    item.cover = Some(cover.clone());
                }
            }
        }
    }
}

fn selector(value: &str) -> Selector {
    Selector::parse(value).expect("valid Workshop selector")
}

fn element_text(value: scraper::ElementRef<'_>) -> String {
    value
        .text()
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}

fn item_image(value: &str) -> Option<String> {
    let mut url = reqwest::Url::parse(value).ok()?;
    if url.scheme() != "https"
        || !matches!(
            url.host_str(),
            Some("images.steamusercontent.com" | "steamuserimages-a.akamaihd.net")
        )
    {
        return None;
    }
    url.set_query(None);
    Some(url.to_string())
}

fn workshop_detail_api(
    value: &Value,
    page: &str,
    app: u64,
    id: u64,
) -> Result<crate::details::Details, String> {
    use crate::details::{Details, Media, ModMetadata, display_date, rich};
    let entry = value["response"]["publishedfiledetails"]
        .as_array()
        .and_then(|rows| rows.first())
        .ok_or("Steam did not return this Workshop item")?;
    if entry["result"].as_u64().is_some_and(|r| r != 1) {
        return Err("Steam did not return a public Workshop item".into());
    }
    if entry["consumer_app_id"]
        .as_u64()
        .is_some_and(|consumer| consumer != app)
    {
        return Err("This Workshop item belongs to another Steam game".into());
    }
    let title = entry["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("Steam did not return a public Workshop item")?
        .to_owned();
    let raw_desc = entry["description"].as_str().unwrap_or_default();
    let markup = super::nexus_details::description_html(raw_desc);
    let description_blocks = rich::parse(&markup, page);
    let description: String = providers::plain_text(&markup).chars().take(600).collect();
    let media = entry["preview_url"]
        .as_str()
        .and_then(item_image)
        .map(|url| {
            vec![Media {
                url,
                preview: String::new(),
                title: String::new(),
                video: false,
            }]
        })
        .unwrap_or_default();
    let mut genres = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for tag in entry["tags"].as_array().into_iter().flatten() {
        if let Some(name) = tag["tag"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && seen.insert(name.to_lowercase())
        {
            genres.push(name.to_owned());
        }
    }
    let released = entry["time_created"]
        .as_u64()
        .filter(|&t| t > 0)
        .map(|t| display_date(&t.to_string()))
        .unwrap_or_default();
    let last_updated = entry["time_updated"]
        .as_u64()
        .filter(|&t| t > 0)
        .map(|t| display_date(&t.to_string()))
        .unwrap_or_default();
    Ok(Details {
        key: format!("workshop:{id}"),
        title,
        store_url: Some(page.into()),
        description,
        description_blocks,
        description_html: Some(markup),
        genres,
        released,
        media,
        mod_metadata: Some(ModMetadata {
            last_updated,
            downloads: entry["subscriptions"].as_u64(),
            likes: entry["favorited"].as_u64(),
            views: entry["views"].as_u64(),
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn workshop_detail_page(
    html: &str,
    page: &str,
    app: u64,
    id: u64,
) -> Result<crate::details::Details, String> {
    use crate::details::{Details, Media, ModMetadata, ModPost, display_date, rich};
    let doc = Html::parse_document(html);
    if doc
        .select(&selector(
            "a[data-appid][href*='store.steampowered.com/app/']",
        ))
        .next()
        .and_then(|node| node.value().attr("data-appid"))
        .and_then(|value| value.parse::<u64>().ok())
        .is_some_and(|value| value != app)
    {
        return Err("This Workshop item belongs to another Steam game".into());
    }
    let select = |css| {
        doc.select(&selector(css))
            .next()
            .map(element_text)
            .unwrap_or_default()
    };
    let title = select(".workshopItemTitle");
    if title.is_empty() {
        return Err("Steam did not return a public Workshop item".into());
    }
    let markup = doc
        .select(&selector("#highlightContent.workshopItemDescription"))
        .next()
        .map(|node| node.inner_html())
        .unwrap_or_default();
    let author = select(".creatorsBlock .friendBlockContent");
    let author = doc
        .select(&selector(".creatorsBlock .friendBlockContent"))
        .next()
        .and_then(|node| node.text().map(str::trim).find(|text| !text.is_empty()))
        .map(str::to_owned)
        .unwrap_or(author);
    let keys = selector(".detailsStatLeft");
    let values = selector(".detailsStatRight");
    let dates = doc
        .select(&keys)
        .map(element_text)
        .zip(doc.select(&values).map(element_text))
        .collect::<HashMap<_, _>>();
    let mut views = None;
    let mut downloads = None;
    let mut likes = None;
    let cells = selector("td");
    for row in doc.select(&selector(".stats_table tr")) {
        let mut cells = row.select(&cells).map(element_text);
        let Some(count) = cells.next() else {
            continue;
        };
        let Some(label) = cells.next() else {
            continue;
        };
        let Some(parsed) = count.replace(',', "").parse::<u64>().ok() else {
            continue;
        };
        if label.eq_ignore_ascii_case("unique visitors") {
            views = Some(parsed);
        } else if label.eq_ignore_ascii_case("current subscribers") {
            downloads = Some(parsed);
        } else if label.eq_ignore_ascii_case("current favorites") {
            likes = Some(parsed);
        }
    }
    let mut genres = Vec::new();
    let mut seen_genres = std::collections::HashSet::new();
    for node in doc.select(&selector(".workshopTags a")) {
        let tag = element_text(node);
        if !tag.is_empty() && seen_genres.insert(tag.to_lowercase()) {
            genres.push(tag);
        }
    }
    let compatibility = workshop_required_items(&doc);
    let screenshots = selector(".highlight_strip_screenshot img, meta[property='og:image']");
    let mut visible = std::collections::HashSet::new();
    let media = doc
        .select(&screenshots)
        .filter_map(|node| {
            let original = node
                .value()
                .attr("src")
                .or_else(|| node.value().attr("content"))?;
            let url = item_image(original)?;
            visible.insert(url.clone()).then(|| Media {
                url,
                preview: String::new(),
                title: String::new(),
                video: false,
            })
        })
        .take(32)
        .collect();
    let comments = doc
        .select(&selector(".commentthread_comment"))
        .filter_map(|node| {
            let (text, links) = node
                .select(&selector(".commentthread_comment_text"))
                .next()
                .map(|body| crate::details::comments::formatted_text(&body.inner_html(), page))?;
            if text.is_empty() {
                return None;
            }
            let author = node
                .select(&selector(".commentthread_author_link"))
                .next()
                .map(element_text)
                .unwrap_or_default();
            let date = node
                .select(&selector(
                    "[data-timestamp].commentthread_comment_timestamp",
                ))
                .next()
                .and_then(|date| date.value().attr("data-timestamp"))
                .map(display_date)
                .unwrap_or_default();
            Some(ModPost {
                author,
                date,
                text,
                links,
                ..Default::default()
            })
        })
        .take(10)
        .collect();
    Ok(Details {
        key: format!("workshop:{id}"),
        title,
        store_url: Some(page.into()),
        description: providers::plain_text(&markup).chars().take(600).collect(),
        description_blocks: rich::parse(&markup, page),
        developers: (!author.is_empty()).then_some(author).into_iter().collect(),
        genres,
        released: dates.get("Posted").cloned().unwrap_or_default(),
        media,
        mod_metadata: Some(ModMetadata {
            last_updated: dates.get("Updated").cloned().unwrap_or_default(),
            compatibility,
            likes,
            downloads,
            views,
            comments,
            ..Default::default()
        }),
        sources: vec![SOURCE.into()],
        ..Default::default()
    })
}

fn workshop_required_items(doc: &Html) -> Vec<crate::details::ModCompatibilityGroup> {
    use crate::details::{ModCompatibilityGroup, ModCompatibilityItem, ModCompatibilityKind};
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for link in doc.select(&selector("#RequiredItems a[href]")) {
        let Some(href) = link.value().attr("href") else {
            continue;
        };
        let Ok(url) = reqwest::Url::parse(href) else {
            continue;
        };
        if !matches!(url.host_str(), Some("steamcommunity.com")) {
            continue;
        }
        let req_id = url
            .query_pairs()
            .find_map(|(k, v)| (k == "id").then(|| v.parse::<u64>().ok()).flatten())
            .filter(|&id| id > 0);
        let name = element_text(link);
        if name.is_empty() {
            continue;
        }
        let canonical_url = req_id
            .map(|id| format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}"))
            .unwrap_or_else(|| href.to_owned());
        if !seen.insert(canonical_url.clone()) {
            continue;
        }
        items.push(ModCompatibilityItem {
            name,
            author: String::new(),
            version: String::new(),
            notes: String::new(),
            url: Some(canonical_url),
            mod_id: req_id.map(|id| format!("workshop:{id}")),
            cover: None,
        });
    }
    if items.is_empty() {
        Vec::new()
    } else {
        vec![ModCompatibilityGroup {
            kind: ModCompatibilityKind::Required,
            title: "Required items".into(),
            items,
        }]
    }
}

fn workshop_changelog(html: &str) -> Vec<crate::details::ModPost> {
    let doc = Html::parse_document(html);
    doc.select(&selector(".changeLogCtn"))
        .filter_map(|node| {
            let body = node.select(&selector("p[id]")).next()?;
            let date = body
                .value()
                .attr("id")
                .map(crate::details::display_date)
                .unwrap_or_default();
            let text = providers::plain_text(&body.inner_html());
            let author = node
                .select(&selector(".changelog.author a"))
                .next()
                .map(element_text)
                .unwrap_or_default();
            Some(crate::details::ModPost {
                date,
                text,
                author,
                ..Default::default()
            })
        })
        .take(10)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catalog_retries_wait_between_failures_and_stop_on_success() {
        for (succeed_at, expected_delays) in [(1, &[][..]), (3, &[1, 2][..]), (5, &[1, 2, 3][..])] {
            let mut attempts = 0;
            let mut delays = Vec::new();
            let result = retry_catalog(
                || {
                    attempts += 1;
                    if attempts == succeed_at {
                        Ok(json!("catalog"))
                    } else {
                        Err(format!("attempt {attempts} failed"))
                    }
                },
                |delay| delays.push(delay.as_secs()),
            );
            assert_eq!(delays, expected_delays);
            assert_eq!(attempts, expected_delays.len() + 1);
            if succeed_at == 5 {
                assert_eq!(result.unwrap_err(), "attempt 4 failed");
            } else {
                assert_eq!(result.unwrap(), json!("catalog"));
            }
        }
    }

    #[test]
    fn decodes_public_workshop_page_and_ignores_other_apps() {
        let queries = json!({
            "queries": [{"state": {"data": {
                "current_page": 2, "total_pages": 3,
                "results": [
                    {"consumer_appid": 730, "publishedfileid": "90", "title": "Test map", "tags": [{"display_name": "Map"}, {"tag": "Co-op"}]},
                    {"consumer_appid": 570, "publishedfileid": "91", "title": "Other game"}
                ]
            }}}]
        });
        let ssr = json!({"renderContext": {"queryData": queries.to_string()}});
        let html = format!(r#"<script type="application/json" id="valve-ssr-data">{ssr}</script>"#);
        let page = workshop_results(&html, 2).unwrap();
        let packages = page["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| package(row, 730))
            .collect::<Vec<_>>();
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].categories, ["Map", "Co-op"]);
        assert_eq!(
            packages[0].page,
            "https://steamcommunity.com/sharedfiles/filedetails/?id=90"
        );
        assert!(workshop_results(&html, 1).is_err());
    }

    #[test]
    fn parses_appworkshop_acf_installed_and_subscribed_items() {
        let acf = r#"
        "AppWorkshop"
        {
            "appid" "881100"
            "WorkshopItemsInstalled"
            {
                "2442641701"
                {
                    "size" "2101"
                }
            }
            "WorkshopItemDetails"
            {
                "2442641701"
                {
                    "subscribedby" "914272618"
                }
                "999999"
                {
                    "subscribedby" "914272618"
                }
                "888888"
                {
                    "subscribedby" "0"
                }
            }
        }
        "#;
        assert_eq!(parse_appworkshop_acf(acf), vec![999999, 2442641701]);
    }

    #[test]
    fn reads_public_workshop_details_and_preserves_original_images() {
        let html = r#"
            <meta property="og:image" content="https://images.steamusercontent.com/example?crop=1">
            <a data-appid="730" href="https://store.steampowered.com/app/730/"></a>
            <div class="workshopItemTitle">Test map</div>
            <div class="workshopItemDescription" id="highlightContent">Map <b>description</b></div>
            <div class="creatorsBlock"><div class="friendBlockContent">Creator<br>Offline</div></div>
            <div class="detailsStatLeft">Posted</div><div class="detailsStatRight">Aug 12</div>
            <div class="detailsStatLeft">Updated</div><div class="detailsStatRight">Aug 13</div>
            <table class="stats_table">
                <tr><td>1,234</td><td>Unique Visitors</td></tr>
                <tr><td>42</td><td>Current Subscribers</td></tr>
                <tr><td>9</td><td>Current Favorites</td></tr>
            </table>
            <div class="workshopTags"><a href="/tag/map">Map</a><a href="/tag/coop">Co-op</a></div>
            <div id="RequiredItems">
                <a href="https://steamcommunity.com/sharedfiles/filedetails/?id=12345">Core Library</a>
            </div>
            <div class="highlight_strip_screenshot"><img src="https://images.steamusercontent.com/example?w=64"></div>
            <div class="commentthread_comment">
                <a class="commentthread_author_link">A player</a>
                <div class="commentthread_comment_text">Nice map! See <a href="/sharedfiles/filedetails/?id=91">this guide</a>.</div>
            </div>"#;
        let page = "https://steamcommunity.com/sharedfiles/filedetails/?id=90";
        assert!(workshop_detail_page(html, page, 570, 90).is_err());
        let details = workshop_detail_page(html, page, 730, 90).unwrap();
        assert_eq!(details.description, "Map description");
        assert_eq!(details.developers, ["Creator"]);
        assert_eq!(details.genres, ["Map", "Co-op"]);
        assert_eq!(details.media.len(), 1);
        assert_eq!(
            details.media[0].url,
            "https://images.steamusercontent.com/example"
        );
        let metadata = details.mod_metadata.unwrap();
        assert_eq!(metadata.last_updated, "Aug 13");
        assert_eq!(metadata.views, Some(1234));
        assert_eq!(metadata.downloads, Some(42));
        assert_eq!(metadata.likes, Some(9));
        assert_eq!(metadata.compatibility.len(), 1);
        assert_eq!(metadata.compatibility[0].items[0].name, "Core Library");
        assert_eq!(
            metadata.compatibility[0].items[0].mod_id.as_deref(),
            Some("workshop:12345")
        );
        assert_eq!(metadata.comments[0].author, "A player");
        let comment = &metadata.comments[0];
        assert_eq!(comment.text, "Nice map! See this guide.");
        assert_eq!(&comment.text[comment.links[0].range.clone()], "this guide");
        assert_eq!(
            comment.links[0].url,
            "https://steamcommunity.com/sharedfiles/filedetails/?id=91"
        );

        let changelog = workshop_changelog(
            r#"<div class="changeLogCtn"><div class="changelog author"><a>Creator</a></div>
            <p id="1711026000">Fixed a wall &amp; a door.</p></div>"#,
        );
        assert_eq!(changelog[0].text, "Fixed a wall & a door.");
        assert_eq!(changelog[0].author, "Creator");
        assert!(!changelog[0].date.is_empty());
    }

    #[test]
    fn workshop_api_fallback_parses_bbcode_and_rejects_wrong_app() {
        let payload = serde_json::json!({
            "response": {
                "publishedfiledetails": [{
                    "result": 1,
                    "publishedfileid": "1279316927",
                    "consumer_app_id": 320240,
                    "title": "We Happy Few Deutsch",
                    "description": "[img]https://i.imgur.com/example.png[/img]\r\n[b]German[/b] translation.",
                    "preview_url": "https://images.steamusercontent.com/ugc/1/cover/?imw=200",
                    "time_created": 1517599700u64,
                    "time_updated": 1517599729u64,
                    "subscriptions": 1078,
                    "favorited": 50,
                    "views": 11091,
                    "tags": [{"tag": "l10n"}]
                }]
            }
        });
        let page = "https://steamcommunity.com/sharedfiles/filedetails/?id=1279316927";
        let details = workshop_detail_api(&payload, page, 320240, 1279316927).unwrap();
        assert_eq!(details.title, "We Happy Few Deutsch");
        assert!(!details.description.contains("[img]"));
        assert!(details.description.contains("German translation."));
        assert_eq!(details.genres, ["l10n"]);
        assert_eq!(
            details.media[0].url,
            "https://images.steamusercontent.com/ugc/1/cover/"
        );
        let meta = details.mod_metadata.unwrap();
        assert_eq!(meta.downloads, Some(1078));
        assert_eq!(meta.likes, Some(50));
        assert_eq!(meta.views, Some(11091));
        assert!(workshop_detail_api(&payload, page, 730, 1279316927).is_err());
    }
}
