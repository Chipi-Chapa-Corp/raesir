use super::*;
use crate::details::{Details, ModMetadata, ModPost, display_date};

impl Manager {
    pub fn details(&self, game: &LibraryGame, id: &str) -> Result<Details, String> {
        if id.starts_with("gamebanana:") {
            return self.gamebanana_details(id);
        }
        if id.starts_with("hexium:") {
            return self.hexium_details(game, id);
        }
        if id.starts_with("workshop:") {
            return self.workshop_details(game, id);
        }
        if id.starts_with("modworkshop:") {
            return self.modworkshop_details(id).or_else(|error| {
                if recipes::for_game(game).is_some() {
                    self.noita_details(game, id)
                } else {
                    Err(error)
                }
            });
        }
        if recipes::for_game(game).is_some() {
            return self.noita_details(game, id);
        }
        if stardew::matches(game) {
            return self.stardew_details(game, id);
        }
        if sneakout::matches(game) {
            return self.sneakout_details(game, id);
        }
        let slug = community(game).ok_or("Thunderstore does not list this game")?;
        let (index, _) = self.catalog(slug, false)?;
        let package = index
            .get_package_by_full_name(id)
            .ok_or("This mod is no longer listed on Thunderstore")?;
        let (owner, name) = id.split_once('-').ok_or("Invalid mod identifier")?;
        let page = format!("https://thunderstore.io/c/{slug}/p/{owner}/{name}/");
        self.thunderstore_like_details(
            game,
            slug,
            id,
            id,
            "https://thunderstore.io",
            page,
            &package,
            Some(&index),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn thunderstore_like_details(
        &self,
        game: &LibraryGame,
        slug: &str,
        key_id: &str,
        full_name: &str,
        host: &str,
        page: String,
        package: &thunderstore_engine::models::Package,
        index: Option<&PackageIndex>,
    ) -> Result<Details, String> {
        let version = package
            .latest_version()
            .ok_or("This mod has no available version")?;
        let (owner, name) = full_name.split_once('-').ok_or("Invalid mod identifier")?;
        let number = version.version_number.clone().unwrap_or_default();
        let url = format!(
            "{host}/api/experimental/package/{}/{}/{}/readme/",
            crate::catalog::encode(owner),
            crate::catalog::encode(name),
            crate::catalog::encode(&number)
        );
        let path = self
            .cache
            .join(slug)
            .join("readmes")
            .join(format!("{}.json", launch::hash(url.as_bytes())));
        let cached: Option<serde_json::Value> = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok());
        let readme = cached.or_else(|| {
            if crate::http::network_disabled() {
                return None;
            }
            let fetch = || -> Result<serde_json::Value, String> {
                let response = crate::http::client()?
                    .get(&url)
                    .timeout(Duration::from_secs(10))
                    .send()
                    .and_then(|r| r.error_for_status())
                    .map_err(|e| e.to_string())?;
                let bytes = crate::util::read_limited(response, 2 * 1024 * 1024)
                    .map_err(|e| e.to_string())?
                    .ok_or("Mod description is too large")?;
                let value: serde_json::Value =
                    serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                if !value["markdown"].is_string() {
                    return Err("Mod description is unavailable".into());
                }
                let _ = crate::storage::write_json(&path, &value);
                Ok(value)
            };
            fetch().ok()
        });
        let summary = version.description.clone().unwrap_or_default();
        let markdown = readme
            .as_ref()
            .and_then(|v| v["markdown"].as_str())
            .unwrap_or(&summary);
        let mut html = String::new();
        pulldown_cmark::html::push_html(
            &mut html,
            pulldown_cmark::Parser::new_ext(
                markdown,
                pulldown_cmark::Options::ENABLE_TABLES
                    | pulldown_cmark::Options::ENABLE_STRIKETHROUGH,
            ),
        );
        let changelog_url = url.replace("/readme/", "/changelog/");
        let changelog = self
            .provider_json_inner(&changelog_url, false, true, || {
                providers::read_json(|| {
                    Ok(providers::http()?
                        .get(&changelog_url)
                        .timeout(Duration::from_secs(6)))
                })
            })
            .ok()
            .and_then(|value| {
                let text = value["markdown"].as_str()?.trim();
                (!text.is_empty()).then(|| ModPost {
                    text: text.into(),
                    ..Default::default()
                })
            })
            .into_iter()
            .collect();
        let downloads = package
            .versions
            .iter()
            .filter_map(|version| version.downloads.map(u64::from))
            .reduce(|total, count| total.saturating_add(count));
        let compatibility = thunderstore_compatibility(slug, host, package, index);
        Ok(Details {
            key: format!("{}:{key_id}", game.key),
            title: name.replace('_', " "),
            store_url: Some(page.clone()),
            description: summary,
            description_blocks: crate::details::rich::parse(&html, &page),
            description_html: Some(html),
            developers: vec![owner.into()],
            genres: package.categories.clone(),
            released: display_date(&package.date_created.date().to_string()),
            mod_metadata: Some(ModMetadata {
                version: number,
                last_updated: display_date(&package.date_updated.date().to_string()),
                compatibility,
                likes: package.rating_score.map(u64::from),
                downloads,
                changelog,
                ..Default::default()
            }),
            updated: crate::util::unix_now(),
            ..Default::default()
        })
    }
}

fn thunderstore_compatibility(
    slug: &str,
    host: &str,
    package: &thunderstore_engine::models::Package,
    index: Option<&PackageIndex>,
) -> Vec<crate::details::ModCompatibilityGroup> {
    use crate::details::{ModCompatibilityGroup, ModCompatibilityItem, ModCompatibilityKind};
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
        let full_name = format!("{owner}-{name}");
        if package.full_name.as_deref() == Some(full_name.as_str()) {
            continue;
        }
        let url = if host.contains("hexium.gg") {
            Some(hexium::page_url(slug, &full_name))
        } else {
            Some(format!(
                "{host}/c/{slug}/p/{}/{}/",
                crate::catalog::encode(owner),
                crate::catalog::encode(name)
            ))
        };
        let cover = index
            .and_then(|idx| idx.get_package_by_full_name(&full_name))
            .and_then(|pkg| pkg.latest_version().and_then(|ver| ver.icon.clone()))
            .filter(|url| crate::details::safe_url(url));
        items.push(ModCompatibilityItem {
            name: name.replace('_', " "),
            author: owner.into(),
            version: dep_ver.into(),
            notes: String::new(),
            url,
            mod_id: Some(full_name),
            cover,
        });
    }
    if items.is_empty() {
        Vec::new()
    } else {
        vec![ModCompatibilityGroup {
            kind: ModCompatibilityKind::Required,
            title: "Required".into(),
            items,
        }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thunderstore_compatibility_maps_dependencies_and_skips_self() {
        let pkg: thunderstore_engine::models::Package = serde_json::from_value(serde_json::json!({
            "name": "CoolMod",
            "full_name": "Author-CoolMod",
            "owner": "Author",
            "categories": [],
            "date_created": "2026-01-01T00:00:00Z",
            "date_updated": "2026-01-02T00:00:00Z",
            "versions": [{
                "name": "CoolMod",
                "version_number": "1.0.0",
                "dependencies": [
                    "Author-CoolMod-1.0.0",
                    "denikson-BepInExPack_Valheim-5.4.2202",
                    "Jotunn-Jotunn-2.20.0"
                ],
                "date_created": "2026-01-01T00:00:00Z"
            }]
        }))
        .unwrap();
        let groups = thunderstore_compatibility("valheim", "https://thunderstore.io", &pkg, None);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].items.len(), 2);
        assert_eq!(
            groups[0].items[0].mod_id.as_deref(),
            Some("denikson-BepInExPack_Valheim")
        );
        assert_eq!(groups[0].items[1].name, "Jotunn");
        assert_eq!(groups[0].items[1].author, "Jotunn");
        assert_eq!(groups[0].items[1].version, "2.20.0");
        assert_eq!(
            groups[0].items[1].url.as_deref(),
            Some("https://thunderstore.io/c/valheim/p/Jotunn/Jotunn/")
        );
    }
}
