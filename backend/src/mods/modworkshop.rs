use super::*;
use serde_json::Value;

const API: &str = "https://api.modworkshop.net";

impl Manager {
    pub fn modworkshop_game(
        &self,
        game: &LibraryGame,
        refresh: bool,
    ) -> Result<Option<u64>, String> {
        // Recipe games already include ModWorkshop in their managed catalog.
        if recipes::for_game(game).is_some() {
            return Ok(None);
        }
        let title = providers::normalized_title(&game.title);
        if title.is_empty() {
            return Ok(None);
        }
        let query = crate::catalog::encode(&game.title);
        let url = format!("{API}/games?query={query}");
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
        let mut games = records(&data)?.iter().filter(|record| {
            record["name"]
                .as_str()
                .is_some_and(|name| providers::normalized_title(name) == title)
        });
        let first = games.next().and_then(|record| record["id"].as_u64());
        Ok(first.filter(|id| games.all(|record| record["id"].as_u64() == Some(*id))))
    }

    pub fn modworkshop_page(
        &self,
        game: u64,
        query: &str,
        page: u32,
        order: CatalogOrder,
        refresh: bool,
    ) -> Result<CatalogPage, String> {
        let url = format!(
            "{API}/games/{game}/mods?page={page}&query={}{}",
            crate::catalog::encode(query),
            if order == CatalogOrder::Downloads {
                "&sort=downloads"
            } else {
                ""
            }
        );
        let data = self.modworkshop_json(&url, refresh, query.is_empty() && page == 1)?;
        let packages = records(&data)?
            .iter()
            .filter(|row| row["game_id"].as_u64() == Some(game) && row["suspended"] != true)
            .filter_map(|row| package(row).ok())
            .collect();
        let next = data["meta"]["last_page"]
            .as_u64()
            .filter(|&last| last > u64::from(page))
            .map(|_| page + 1);
        Ok(CatalogPage {
            packages,
            next,
            ..Default::default()
        })
    }

    fn modworkshop_json(&self, url: &str, refresh: bool, cached: bool) -> Result<Value, String> {
        let fetch = || {
            providers::read_json(|| {
                Ok(providers::http()?.get(url).timeout(Duration::from_secs(10)))
            })
        };
        if cached {
            self.provider_json_inner(url, refresh, true, fetch)
        } else {
            fetch()
        }
    }

    pub(super) fn modworkshop_files_for_game(
        &self,
        game: &LibraryGame,
        id: &str,
    ) -> Result<Vec<ModFile>, String> {
        let game_id = self
            .modworkshop_game(game, false)?
            .ok_or("ModWorkshop does not list this game")?;
        let id = id
            .strip_prefix("modworkshop:")
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .ok_or("Invalid ModWorkshop mod")?;
        let value = self.modworkshop_json(&format!("{API}/mods/{id}"), false, true)?;
        if value["game_id"].as_u64() != Some(game_id) {
            return Err("This mod belongs to another game".into());
        }
        if value["disable_mod_managers"].as_bool() == Some(true) {
            return Err("This author requests installation from the mod page".into());
        }
        let files = self.modworkshop_json(&format!("{API}/mods/{id}/files"), false, false)?;
        let files = files["data"].as_array().ok_or("Invalid file list")?;
        Ok(files
            .iter()
            .filter_map(|f| {
                let fid = f["id"].as_u64()?;
                let url = f["download_url"].as_str()?;
                if !url.starts_with("https://") {
                    return None;
                }
                Some(ModFile {
                    id: fid,
                    label: format!(
                        "{} {} ({})",
                        f["name"].as_str().unwrap_or("Mod file"),
                        f["version"].as_str().unwrap_or(""),
                        f["type"].as_str().unwrap_or("archive")
                    ),
                })
            })
            .collect())
    }

    pub(super) fn modworkshop_download_for_game(
        &self,
        game: &LibraryGame,
        id: &str,
        selected_file: Option<u64>,
        cancelled: impl Fn() -> bool,
    ) -> Result<(InstalledMod, u64, String, tempfile::NamedTempFile), String> {
        let game_id = self
            .modworkshop_game(game, false)?
            .ok_or("ModWorkshop does not list this game")?;
        let digits = id
            .strip_prefix("modworkshop:")
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .ok_or("Invalid ModWorkshop mod")?;
        let value = self.modworkshop_json(&format!("{API}/mods/{digits}"), true, false)?;
        if value["game_id"].as_u64() != Some(game_id) {
            return Err("This mod belongs to another game".into());
        }
        if value["disable_mod_managers"].as_bool() == Some(true) {
            return Err("This author requests installation from the mod page".into());
        }
        let files = self.modworkshop_json(&format!("{API}/mods/{digits}/files"), true, false)?;
        let files = files["data"]
            .as_array()
            .ok_or("This mod has no hosted files")?;
        let file = if let Some(fid) = selected_file {
            files.iter().find(|f| f["id"].as_u64() == Some(fid))
        } else if let Some(primary) = value["download_id"].as_u64() {
            files
                .iter()
                .find(|f| f["id"].as_u64() == Some(primary))
                .or_else(|| files.first())
        } else {
            files.first()
        }
        .ok_or("No hosted download file is available for this ModWorkshop mod")?;
        let file_id = file["id"].as_u64().ok_or("Missing ModWorkshop file ID")?;
        let url = file["download_url"]
            .as_str()
            .filter(|u| u.starts_with("https://"))
            .ok_or("This file has no HTTPS download URL")?;
        let revision = file["updated_at"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| file_id.to_string());
        if crate::http::network_disabled() {
            return Err("Mod networking is disabled".into());
        }
        let mut response = providers::http()?
            .get(url)
            .timeout(Duration::from_secs(300))
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|e| format!("ModWorkshop download failed: {e}"))?;
        if response.url().scheme() != "https" {
            return Err("ModWorkshop download redirected away from HTTPS".into());
        }
        const MAX: u64 = 1024 * 1024 * 1024;
        if response.content_length().is_some_and(|bytes| bytes > MAX) {
            return Err("ModWorkshop archive exceeds 1 GiB".into());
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
                return Err("ModWorkshop archive exceeds 1 GiB".into());
            }
            archive
                .write_all(&buffer[..bytes])
                .map_err(|e| e.to_string())?;
        }
        if total == 0 {
            return Err("ModWorkshop returned an empty archive".into());
        }
        let pkg = package(&value)?;
        let version = file["version"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or(pkg.version);
        let installed = InstalledMod {
            id: pkg.id,
            name: pkg.name,
            owner: pkg.owner,
            version,
            enabled: true,
            local: false,
            dependencies: Vec::new(),
            automatic: false,
            hexium: false,
        };
        Ok((installed, file_id, revision, archive))
    }

    pub(super) fn modworkshop_latest_revision(
        &self,
        id: &str,
        file_id: Option<u64>,
    ) -> Result<Option<(u64, String, String)>, String> {
        let digits = id
            .strip_prefix("modworkshop:")
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .ok_or("Invalid ModWorkshop mod")?;
        let value = self.modworkshop_json(&format!("{API}/mods/{digits}"), true, false)?;
        if value["disable_mod_managers"].as_bool() == Some(true) {
            return Ok(None);
        }
        let files = self.modworkshop_json(&format!("{API}/mods/{digits}/files"), true, false)?;
        let Some(files) = files["data"].as_array() else {
            return Ok(None);
        };
        let chosen = file_id
            .and_then(|fid| files.iter().find(|f| f["id"].as_u64() == Some(fid)))
            .or_else(|| {
                value["download_id"]
                    .as_u64()
                    .and_then(|pid| files.iter().find(|f| f["id"].as_u64() == Some(pid)))
            })
            .or_else(|| (files.len() == 1).then(|| &files[0]));
        let Some(chosen) = chosen else {
            return Ok(None);
        };
        let fid = chosen["id"].as_u64().ok_or("Missing ModWorkshop file ID")?;
        let revision = chosen["updated_at"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| fid.to_string());
        let version = chosen["version"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| value["custom_version"].as_str())
            .unwrap_or_default()
            .to_owned();
        Ok(Some((fid, revision, version)))
    }
}

fn records(data: &Value) -> Result<&[Value], String> {
    data["data"]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| "Invalid ModWorkshop catalog".into())
}

pub(super) fn package(value: &Value) -> Result<Package, String> {
    let id = value["id"].as_u64().ok_or("Missing ModWorkshop ID")?;
    let icon = value["thumbnail"]["file"]
        .as_str()
        .map(|name| format!("https://storage.modworkshop.net/mods/images/{name}"))
        .unwrap_or_default();
    let description = value["short_desc"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| value["desc"].as_str())
        .unwrap_or("")
        .chars()
        .take(600)
        .collect();
    Ok(Package {
        id: format!("modworkshop:{id}"),
        name: value["name"].as_str().unwrap_or("Untitled mod").into(),
        owner: value["user"]["name"].as_str().unwrap_or("").into(),
        description,
        version: value["custom_version"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("Latest file")
            .into(),
        page: format!("https://modworkshop.net/mod/{id}"),
        icon,
        downloads: value["downloads"].as_u64().unwrap_or(0),
        deprecated: false,
        categories: value["category"]["name"]
            .as_str()
            .map(|s| vec![s.into()])
            .unwrap_or_default(),
        source: "ModWorkshop".into(),
    })
}

impl Manager {
    pub(super) fn modworkshop_details(&self, id: &str) -> Result<crate::details::Details, String> {
        use crate::details::{Details, Media, ModMetadata, ModPost, display_date, rich};
        let id = id
            .strip_prefix("modworkshop:")
            .and_then(|value| value.parse::<u64>().ok())
            .ok_or("Invalid ModWorkshop mod ID")?;
        let url = format!("{API}/mods/{id}");
        let data = self.modworkshop_json(&url, false, true)?;
        let package = package(&data)?;
        if package.id != format!("modworkshop:{id}") || data["suspended"] == true {
            return Err("ModWorkshop item is unavailable".into());
        }
        let field = |key: &str| data[key].as_str().unwrap_or_default();
        let mut markdown = field("desc").to_owned();
        if !field("instructions").trim().is_empty() {
            markdown.push_str("\n\n## Installation\n\n");
            markdown.push_str(field("instructions"));
        }
        let mut html = String::new();
        pulldown_cmark::html::push_html(
            &mut html,
            pulldown_cmark::Parser::new_ext(
                &markdown,
                pulldown_cmark::Options::ENABLE_TABLES
                    | pulldown_cmark::Options::ENABLE_STRIKETHROUGH,
            ),
        );
        let media = data["images"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|image| {
                let file = image["file"].as_str()?;
                (image["visible"] != false
                    && !file.is_empty()
                    && file
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)))
                .then(|| Media {
                    url: format!("https://storage.modworkshop.net/mods/images/{file}"),
                    ..Default::default()
                })
            })
            .take(32)
            .collect();
        let comments = if data["comments_disabled"] == true {
            Vec::new()
        } else {
            self.modworkshop_json(&format!("{url}/comments"), false, true)
                .ok()
                .and_then(|data| {
                    Some(
                        records(&data)
                            .ok()?
                            .iter()
                            .filter_map(|row| {
                                let (text, links) = crate::details::comments::markdown_text(
                                    row["content"].as_str()?,
                                    &package.page,
                                );
                                (!text.is_empty()).then(|| ModPost {
                                    text,
                                    links,
                                    author: row["user"]["name"].as_str().unwrap_or_default().into(),
                                    date: display_date(
                                        row["created_at"].as_str().unwrap_or_default(),
                                    ),
                                    ..Default::default()
                                })
                            })
                            .take(10)
                            .collect(),
                    )
                })
                .unwrap_or_default()
        };
        let changelog = (!field("changelog").trim().is_empty())
            .then(|| ModPost {
                date: display_date(field("bumped_at")),
                text: providers::plain_text(field("changelog")),
                ..Default::default()
            })
            .into_iter()
            .collect();
        let compatibility = modworkshop_compatibility(&data["dependencies"]);
        Ok(Details {
            key: package.id,
            title: package.name,
            description: package.description,
            description_blocks: rich::parse(&html, &package.page),
            developers: (!package.owner.is_empty())
                .then_some(package.owner)
                .into_iter()
                .collect(),
            genres: package.categories,
            released: display_date(data["published_at"].as_str().unwrap_or(field("created_at"))),
            store_url: Some(package.page),
            media,
            mod_metadata: Some(ModMetadata {
                install_blocker: (data["disable_mod_managers"] == true)
                    .then(|| "The author requires installation from the mod page.".into()),
                version: data["version"]
                    .as_str()
                    .filter(|value| !value.is_empty())
                    .unwrap_or(field("custom_version"))
                    .into(),
                last_updated: display_date(field("updated_at")),
                compatibility,
                likes: data["likes"].as_u64(),
                downloads: data["downloads"].as_u64(),
                views: data["views"].as_u64(),
                changelog,
                comments,
                ..Default::default()
            }),
            ..Default::default()
        })
    }
}

fn modworkshop_compatibility(
    value: &Value,
) -> Vec<crate::details::ModCompatibilityGroup> {
    use crate::details::{
        ModCompatibilityGroup, ModCompatibilityItem, ModCompatibilityKind, safe_url,
    };
    let mut required = Vec::new();
    let mut optional = Vec::new();
    for dep in value.as_array().into_iter().flatten() {
        let dep_mod = &dep["mod"];
        let dep_id = dep["mod_id"]
            .as_u64()
            .or_else(|| dep_mod["id"].as_u64())
            .filter(|&id| id > 0);
        let name = dep_mod["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| dep["name"].as_str().filter(|s| !s.trim().is_empty()));
        let Some(name) = name else {
            continue;
        };
        let url = dep["url"]
            .as_str()
            .filter(|u| safe_url(u))
            .map(str::to_owned)
            .or_else(|| dep_id.map(|id| format!("https://modworkshop.net/mod/{id}")));
        let cover = dep_mod["thumbnail"]["file"]
            .as_str()
            .filter(|file| {
                !file.is_empty()
                    && file
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            })
            .map(|file| format!("https://storage.modworkshop.net/mods/images/{file}"));
        let item = ModCompatibilityItem {
            name: name.trim().into(),
            author: dep_mod["user"]["name"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .into(),
            version: dep_mod["version"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| dep_mod["custom_version"].as_str())
                .unwrap_or_default()
                .trim()
                .into(),
            notes: String::new(),
            url,
            mod_id: dep_id.map(|id| format!("modworkshop:{id}")),
            cover,
        };
        if dep["optional"].as_bool() == Some(true) {
            optional.push(item);
        } else {
            required.push(item);
        }
    }
    let mut groups = Vec::new();
    if !required.is_empty() {
        groups.push(ModCompatibilityGroup {
            kind: ModCompatibilityKind::Required,
            title: "Required".into(),
            items: required,
        });
    }
    if !optional.is_empty() {
        groups.push(ModCompatibilityGroup {
            kind: ModCompatibilityKind::Optional,
            title: "Optional".into(),
            items: optional,
        });
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn modworkshop_compatibility_separates_required_and_optional_dependencies() {
        let deps = json!([
            {
                "mod_id": 14924,
                "optional": false,
                "mod": {"id": 14924, "name": "BeardLib", "version": "4.8", "user": {"name": "Luffyyy"}}
            },
            {
                "name": "SuperBLT",
                "url": "https://superblt.znix.xyz/",
                "optional": true
            }
        ]);
        let groups = modworkshop_compatibility(&deps);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].title, "Required");
        assert_eq!(groups[0].items[0].name, "BeardLib");
        assert_eq!(groups[0].items[0].mod_id.as_deref(), Some("modworkshop:14924"));
        assert_eq!(groups[1].title, "Optional");
        assert_eq!(groups[1].items[0].name, "SuperBLT");
        assert_eq!(
            groups[1].items[0].url.as_deref(),
            Some("https://superblt.znix.xyz/")
        );
    }
}
