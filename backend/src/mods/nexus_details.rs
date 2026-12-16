use super::{Manager, nexus, providers};
use crate::details::{
    Details, Media, ModCompatibilityGroup, ModCompatibilityItem, ModCompatibilityKind, ModMetadata,
    ModPost, ModRequirement, display_date, rich, safe_url,
};
use bbscope::{BBCode, BBCodeTagConfig, ScopeInfo};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

#[derive(Deserialize)]
struct Mod {
    game_id: String,
    name: String,
    author: Option<String>,
    description: Option<String>,
    version: Option<String>,
    category: Option<Category>,
    #[serde(default)]
    gallery_images: Vec<GalleryImage>,
    #[serde(default)]
    stats: NexusStats,
}

#[derive(Default, Deserialize)]
struct NexusStats {
    endorsements: Option<u64>,
    downloads: Option<u64>,
    views: Option<u64>,
}

#[derive(Deserialize)]
struct Category {
    name: String,
}

#[derive(Deserialize)]
struct GalleryImage {
    url: String,
    thumbnail_url: Option<String>,
    title: Option<String>,
}

impl Manager {
    pub fn nexus_details(&self, domain: &str, id: &str) -> Result<Details, String> {
        let id = nexus::package_id(id)?;
        let url = format!("https://api.nexusmods.com/v3/games/{domain}/mods/{id}");
        let response = self.provider_json_inner(&url, false, true, || {
            providers::read_json(|| {
                Ok(nexus::nexus_headers(providers::http()?.get(&url))
                    .timeout(Duration::from_secs(10)))
            })
        })?;
        let data: Mod = serde_json::from_value(response["data"].clone())
            .map_err(|_| "Nexus Mods returned incomplete mod details")?;
        let extra = self
            .nexus_detail_metadata(&data.game_id, id)
            .unwrap_or_default();
        let mut details = decode_details(data, &extra, domain, id);
        if let Some(meta) = details.mod_metadata.as_mut() {
            self.enrich_compatibility(&extra["modRequirements"], &mut meta.compatibility);
        }
        Ok(details)
    }

    fn enrich_compatibility(
        &self,
        requirements: &Value,
        groups: &mut [ModCompatibilityGroup],
    ) {
        let mut ids = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for node in requirements["nexusRequirements"]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let (Some(game_id), Some(mod_id)) = (
                node["gameId"].as_str().and_then(|s| s.parse::<u64>().ok()),
                node["modId"].as_str().and_then(|s| s.parse::<u64>().ok()),
            ) && game_id > 0
                && mod_id > 0
                && seen.insert((game_id, mod_id))
            {
                ids.push((game_id, mod_id));
            }
        }
        if !ids.is_empty()
            && let Ok(nodes) = self.nexus_legacy_mods(&ids)
        {
            apply_legacy_mod_metadata(groups, requirements, &nodes);
        }
        for group in groups {
            for item in &mut group.items {
                if item.cover.is_none()
                    && let Some(url) = item.url.as_deref()
                    && let Some((owner, name)) = thunderstore_package_from_url(url)
                {
                    item.cover = self.thunderstore_package_icon(&owner, &name);
                }
            }
        }
    }

    fn nexus_legacy_mods(&self, ids: &[(u64, u64)]) -> Result<Vec<Value>, String> {
        let vars: Vec<Value> = ids
            .iter()
            .map(|&(game_id, mod_id)| json!({"gameId": game_id, "modId": mod_id}))
            .collect();
        let body = json!({
            "query": "query Related($ids: [CompositeIdInput!]!, $count: Int!) { legacyMods(ids: $ids, count: $count) { nodes { gameId modId author version thumbnailLargeUrl thumbnailUrl pictureUrl } } }",
            "variables": {"ids": vars, "count": ids.len()}
        });
        let response =
            self.provider_json_inner(&format!("{}\n{body}", nexus::GRAPHQL), false, true, || {
                providers::read_json(|| Ok(nexus::graphql(&body)?.timeout(Duration::from_secs(6))))
            })?;
        Ok(response["data"]["legacyMods"]["nodes"]
            .as_array()
            .cloned()
            .unwrap_or_default())
    }

    fn thunderstore_package_icon(&self, owner: &str, name: &str) -> Option<String> {
        let url = format!(
            "https://thunderstore.io/api/experimental/package/{}/{}/",
            crate::catalog::encode(owner),
            crate::catalog::encode(name)
        );
        let value = self
            .provider_json_inner(&url, false, true, || {
                providers::read_json(|| Ok(providers::http()?.get(&url).timeout(Duration::from_secs(6))))
            })
            .ok()?;
        value["latest"]["icon"]
            .as_str()
            .filter(|icon| safe_url(icon))
            .map(str::to_owned)
    }

    fn nexus_detail_metadata(&self, game: &str, id: u64) -> Result<Value, String> {
        let body = json!({
            "query": "query Mod($game: ID!, $id: ID!) { mod(gameId: $game, modId: $id) { summary createdAt updatedAt modRequirements { nexusRequirements(count: 30) { nodes { gameId modId modName url notes } } dlcRequirements { gameExpansion { name } notes } } } modFiles(modId: $id, gameId: $game) { fileId name version category changelogText date } }",
            "variables": {"game": game, "id": id.to_string()}
        });
        self.provider_json_inner(&format!("{}\n{body}", nexus::GRAPHQL), false, true, || {
            let value =
                providers::read_json(
                    || Ok(nexus::graphql(&body)?.timeout(Duration::from_secs(6))),
                )?;
            let mut node = value["data"]["mod"]
                .as_object()
                .cloned()
                .ok_or_else(|| "Nexus Mods returned incomplete metadata".to_owned())?;
            if let Some(files) = value["data"]["modFiles"].as_array() {
                node.insert("modFiles".into(), Value::Array(files.clone()));
            }
            Ok(Value::Object(node))
        })
    }
}

fn decode_details(data: Mod, extra: &Value, domain: &str, id: u64) -> Details {
    let page = nexus::mod_url(domain, id);
    let markup = data
        .description
        .as_deref()
        .map(description_html)
        .unwrap_or_default();
    let descriptions = rich::parse(&markup, &page);
    let mut media = data
        .gallery_images
        .into_iter()
        .filter_map(|image| {
            let url = nexus::image_url(Some(image.url))?;
            let preview = nexus::image_url(image.thumbnail_url).unwrap_or_else(|| url.clone());
            Some(Media {
                url,
                preview,
                title: image.title.unwrap_or_default(),
                video: false,
            })
        })
        .collect::<Vec<_>>();
    let mut visible = std::collections::HashSet::new();
    media.retain(|m| visible.insert(m.url.clone()));
    let summary = extra["summary"].as_str().unwrap_or_default();
    let requirements = mod_requirements(&extra["modRequirements"], domain, &data.game_id);
    let compatibility = mod_compatibility(&extra["modRequirements"], domain, &data.game_id);
    let changelog = mod_changelogs(&extra["modFiles"]);
    Details {
        key: format!("{domain}:nexus:{id}"),
        title: data.name,
        store_url: Some(page),
        description: summary.into(),
        description_blocks: descriptions,
        description_html: Some(markup),
        developers: data
            .author
            .into_iter()
            .filter(|author| !author.trim().is_empty())
            .collect(),
        genres: data
            .category
            .into_iter()
            .map(|category| category.name)
            .collect(),
        released: display_date(extra["createdAt"].as_str().unwrap_or_default()),
        media,
        mod_metadata: Some(ModMetadata {
            version: data.version.unwrap_or_default(),
            last_updated: display_date(extra["updatedAt"].as_str().unwrap_or_default()),
            requirements,
            compatibility,
            likes: data.stats.endorsements,
            downloads: data.stats.downloads,
            views: data.stats.views,
            changelog,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn mod_compatibility(
    value: &Value,
    domain: &str,
    game_id: &str,
) -> Vec<ModCompatibilityGroup> {
    let mut mod_items = Vec::new();
    for node in value["nexusRequirements"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let Some(name) = node["modName"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
        else {
            continue;
        };
        let same_game_id = (node["gameId"].as_str() == Some(game_id))
            .then(|| node["modId"].as_str()?.parse::<u64>().ok())
            .flatten()
            .filter(|&id| id > 0);
        let url = node["url"]
            .as_str()
            .filter(|url| safe_url(url))
            .map(str::to_owned)
            .or_else(|| same_game_id.map(|id| nexus::mod_url(domain, id)));
        mod_items.push(ModCompatibilityItem {
            name: name.into(),
            author: String::new(),
            version: String::new(),
            notes: node["notes"].as_str().unwrap_or_default().trim().into(),
            url,
            mod_id: same_game_id.map(|id| format!("nexus:{id}")),
            cover: None,
        });
    }
    let mut dlc_items = Vec::new();
    for node in value["dlcRequirements"].as_array().into_iter().flatten() {
        if let Some(name) = node["gameExpansion"]["name"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
        {
            dlc_items.push(ModCompatibilityItem {
                name: name.into(),
                author: String::new(),
                version: String::new(),
                notes: node["notes"].as_str().unwrap_or_default().trim().into(),
                url: None,
                mod_id: None,
                cover: None,
            });
        }
    }
    let mut groups = Vec::new();
    if !mod_items.is_empty() {
        groups.push(ModCompatibilityGroup {
            kind: ModCompatibilityKind::Required,
            title: "Required mods".into(),
            items: mod_items,
        });
    }
    if !dlc_items.is_empty() {
        groups.push(ModCompatibilityGroup {
            kind: ModCompatibilityKind::Required,
            title: "Required DLC".into(),
            items: dlc_items,
        });
    }
    groups
}

fn apply_legacy_mod_metadata(
    groups: &mut [ModCompatibilityGroup],
    requirements: &Value,
    nodes: &[Value],
) {
    let meta_by_key: std::collections::HashMap<(u64, u64), (Option<String>, String, String)> =
        nodes
            .iter()
            .filter_map(|node| {
                let game_id = node["gameId"].as_u64()?;
                let mod_id = node["modId"].as_u64()?;
                let cover = nexus::image_url(node["thumbnailLargeUrl"].as_str().map(str::to_owned))
                    .or_else(|| nexus::image_url(node["thumbnailUrl"].as_str().map(str::to_owned)))
                    .or_else(|| nexus::image_url(node["pictureUrl"].as_str().map(str::to_owned)));
                let author = node["author"].as_str().unwrap_or_default().trim().into();
                let version = node["version"].as_str().unwrap_or_default().trim().into();
                Some(((game_id, mod_id), (cover, author, version)))
            })
            .collect();
    let Some(mod_group) = groups
        .iter_mut()
        .find(|group| group.title == "Required mods")
    else {
        return;
    };
    let req_nodes = requirements["nexusRequirements"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|node| {
            node["modName"]
                .as_str()
                .is_some_and(|name| !name.trim().is_empty())
        });
    for (item, req) in mod_group.items.iter_mut().zip(req_nodes) {
        let Some(game_id) = req["gameId"].as_str().and_then(|s| s.parse::<u64>().ok()) else {
            continue;
        };
        let Some(mod_id) = req["modId"].as_str().and_then(|s| s.parse::<u64>().ok()) else {
            continue;
        };
        if let Some((cover, author, version)) = meta_by_key.get(&(game_id, mod_id)) {
            if item.cover.is_none() {
                item.cover = cover.clone();
            }
            if item.author.is_empty() {
                item.author = author.clone();
            }
            if item.version.is_empty() {
                item.version = version.clone();
            }
        }
    }
}

pub fn thunderstore_package_from_url(url: &str) -> Option<(String, String)> {
    let parsed = reqwest::Url::parse(url).ok()?;
    if parsed.scheme() != "https" {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    if host != "thunderstore.io" && !host.ends_with(".thunderstore.io") {
        return None;
    }
    let segments: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
    let (owner, name) = match segments.as_slice() {
        ["c", _, "p", owner, name, ..] => (*owner, *name),
        ["package", owner, name, ..] => (*owner, *name),
        _ => return None,
    };
    let valid = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    };
    (valid(owner) && valid(name)).then(|| (owner.to_owned(), name.to_owned()))
}

fn mod_changelogs(value: &Value) -> Vec<ModPost> {
    let mut rows: Vec<(u64, String, String, String)> = Vec::new();
    for file in value.as_array().into_iter().flatten() {
        let lines: Vec<&str> = file["changelogText"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }
        let date_ts = file["date"].as_u64().unwrap_or(0);
        let version = file["version"].as_str().unwrap_or_default().trim();
        let name = file["name"].as_str().unwrap_or_default().trim();
        let title = if !version.is_empty() {
            format!("Version {version}")
        } else {
            name.to_owned()
        };
        let date = if date_ts > 0 {
            display_date(&date_ts.to_string())
        } else {
            String::new()
        };
        let text = lines.join("\n");
        rows.push((date_ts, title, date, text));
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen = std::collections::HashSet::new();
    rows.into_iter()
        .filter(|(_, title, _, text)| seen.insert((title.clone(), text.clone())))
        .take(12)
        .map(|(_, title, date, text)| ModPost {
            title,
            author: String::new(),
            date,
            text,
            links: Vec::new(),
        })
        .collect()
}

fn mod_requirements(value: &Value, domain: &str, game_id: &str) -> Vec<ModRequirement> {
    let mut requirements = Vec::new();
    for node in value["nexusRequirements"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let Some(name) = node["modName"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
        else {
            continue;
        };
        let url = node["url"]
            .as_str()
            .filter(|url| safe_url(url))
            .map(str::to_owned)
            .or_else(|| {
                if node["gameId"].as_str()? != game_id {
                    return None;
                }
                let id = node["modId"].as_str()?.parse::<u64>().ok()?;
                (id > 0).then(|| nexus::mod_url(domain, id))
            });
        requirements.push(ModRequirement {
            name: name.into(),
            notes: node["notes"].as_str().unwrap_or_default().into(),
            url,
        });
    }
    for node in value["dlcRequirements"].as_array().into_iter().flatten() {
        if let Some(name) = node["gameExpansion"]["name"].as_str() {
            requirements.push(ModRequirement {
                name: name.into(),
                notes: node["notes"].as_str().unwrap_or_default().into(),
                url: None,
            });
        }
    }
    requirements
}

pub(super) fn description_html(source: &str) -> String {
    static PARSER: LazyLock<BBCode> = LazyLock::new(|| {
        let mut config = BBCodeTagConfig::extended();
        config.accepted_tags.retain(|tag| tag != "spoiler");
        let mut tags = Vec::new();
        for tag in ["size", "color", "font"] {
            BBCode::add_tagmatcher(&mut tags, tag, ScopeInfo::default(), None, None)
                .expect("static Nexus BBCode tag");
        }
        for tag in ["center", "left", "right", "spoiler"] {
            let scope = ScopeInfo::basic(Arc::new(|_, body, _| format!("<div>{body}</div>")));
            BBCode::add_tagmatcher(&mut tags, tag, scope, None, None)
                .expect("static Nexus BBCode tag");
        }
        BBCode::from_config(config, Some(tags)).expect("static BBCode parser")
    });
    // Nexus combines BBCode with HTML line breaks.
    let source = source
        .replace("<br />", "\n")
        .replace("<br/>", "\n")
        .replace("<br>", "\n")
        .replace('\u{feff}', "");
    PARSER.parse(&source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_nexus_response_uses_string_game_ids_and_builds_requirement_links() {
        let data: Mod = serde_json::from_value(json!({
            "game_id": "1303", "name": "Fixture Mod", "version": "1.2",
            "gallery_images": [{"url": "https://images.nexusmods.com/fixture.png"}]
        }))
        .unwrap();
        let extra = json!({
            "modRequirements": {
                "nexusRequirements": {"nodes": [
                    {"gameId": "1303", "modId": "24", "modName": "Fixture Requirement", "url": "", "notes": "Needed"}
                ]},
                "dlcRequirements": [
                    {"gameExpansion": {"name": "Expansion"}, "notes": "Required"}
                ]
            },
            "modFiles": [
                {"fileId": 1, "name": "Old", "version": "1.0", "date": 1700000000, "changelogText": ["Initial release"]},
                {"fileId": 2, "name": "New", "version": "1.2", "date": 1710000000, "changelogText": ["Fixed crash", "Added UI"]},
                {"fileId": 3, "name": "Dup", "version": "1.2", "date": 1710000000, "changelogText": ["Fixed crash", "Added UI"]}
            ]
        });
        let details = decode_details(data, &extra, "stardewvalley", 45);
        assert_eq!(details.media.len(), 1);
        let metadata = details.mod_metadata.unwrap();
        assert_eq!(metadata.version, "1.2");
        assert_eq!(
            metadata.requirements[0].url.as_deref(),
            Some("https://www.nexusmods.com/stardewvalley/mods/24")
        );
        assert_eq!(metadata.compatibility.len(), 2);
        assert_eq!(
            metadata.compatibility[0].items[0].mod_id.as_deref(),
            Some("nexus:24")
        );
        assert_eq!(metadata.compatibility[1].items[0].name, "Expansion");
        assert_eq!(metadata.changelog.len(), 2);
        assert_eq!(metadata.changelog[0].title, "Version 1.2");
        assert_eq!(metadata.changelog[0].text, "Fixed crash\nAdded UI");
        assert_eq!(metadata.changelog[1].title, "Version 1.0");
    }

    #[test]
    fn nexus_description_preserves_formatting_images_and_links() {
        let source = "[size=3][b]Update[/b][/size]<br />[url=https://example.org/wiki]Read the guide[/url][img]https://images.nexusmods.com/screenshot.png[/img]";
        let blocks = rich::parse(
            &description_html(source),
            "https://www.nexusmods.com/game/mods/1",
        );
        assert!(
            matches!(&blocks[0], rich::Block::Text(text) if text.spans.iter().any(|s| s.text == "Update" && s.style.bold))
        );
        assert!(
            matches!(&blocks[0], rich::Block::Text(text) if text.spans.iter().any(|s| s.text == "Read the guide" && s.style.link.as_deref() == Some("https://example.org/wiki")))
        );
        assert!(
            matches!(&blocks[1], rich::Block::Image { url, .. } if url == "https://images.nexusmods.com/screenshot.png")
        );
    }

    #[test]
    fn legacy_mod_metadata_populates_requirement_covers_and_parses_thunderstore_urls() {
        let extra = json!({
            "modRequirements": {
                "nexusRequirements": {"nodes": [
                    {"gameId": "3667", "modId": "1138", "modName": "Jotunn", "url": "", "notes": "Required"},
                    {"gameId": "0", "modId": "0", "modName": "BepInEx", "url": "https://valheim.thunderstore.io/package/denikson/BepInExPack_Valheim/", "notes": ""}
                ]}
            }
        });
        let mut groups = mod_compatibility(&extra["modRequirements"], "valheim", "3667");
        let legacy_nodes = vec![json!({
            "gameId": 3667,
            "modId": 1138,
            "author": "Valheim Modding",
            "version": "2.30.3",
            "thumbnailLargeUrl": "https://images.nexusmods.com/mod-images/3667/t/large/11/1138/jotunn.png",
            "thumbnailUrl": "https://staticdelivery.nexusmods.com/mods/3667/images/thumbnails/1138/jotunn.png"
        })];
        apply_legacy_mod_metadata(&mut groups, &extra["modRequirements"], &legacy_nodes);
        assert_eq!(
            groups[0].items[0].cover.as_deref(),
            Some("https://images.nexusmods.com/mod-images/3667/t/large/11/1138/jotunn.png")
        );
        assert_eq!(groups[0].items[0].author, "Valheim Modding");
        assert_eq!(groups[0].items[0].version, "2.30.3");
        assert_eq!(groups[0].items[1].cover, None);

        assert_eq!(
            thunderstore_package_from_url(
                "https://valheim.thunderstore.io/package/denikson/BepInExPack_Valheim/"
            ),
            Some(("denikson".into(), "BepInExPack_Valheim".into()))
        );
        assert_eq!(
            thunderstore_package_from_url(
                "https://thunderstore.io/c/valheim/p/ValheimModding/Jotunn/"
            ),
            Some(("ValheimModding".into(), "Jotunn".into()))
        );
        assert_eq!(
            thunderstore_package_from_url("http://valheim.thunderstore.io/package/a/b/"),
            None
        );
        assert_eq!(
            thunderstore_package_from_url("https://example.com/package/a/b/"),
            None
        );
    }
}
