use super::*;
use crate::{discovery, epic, epic_v2, steam};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub fn scan(scan: &mut Scan<'_>, custom_path: Option<&Path>) {
    let mut profiles = Vec::new();
    if let Some(custom) = custom_path
        && custom.is_dir()
        && (custom.join("installations.jsonl").is_file() || custom.join("cache/prod").is_dir())
    {
        profiles.push(Location {
            path: custom.to_path_buf(),
            os: Os::host(),
            local: true,
            client: "Epic v2".into(),
            drive_c: None,
        });
    }
    for home in &scan.homes {
        for suffix in [
            ".local/share/com.epicgames.eglv2",
            ".config/com.epicgames.eglv2",
            ".var/app/com.epicgames.eglv2/data/com.epicgames.eglv2",
            ".var/app/com.epicgames.eglv2/config/com.epicgames.eglv2",
            ".var/app/com.epicgames.launcher/data/com.epicgames.eglv2",
            ".var/app/com.epicgames.launcher/config/com.epicgames.eglv2",
            "AppData/Local/com.epicgames.eglv2",
        ] {
            profiles.push(Location {
                path: home.path.join(suffix),
                ..home.clone()
            });
        }
    }
    if let Some(data) = std::env::var_os("XDG_DATA_HOME") {
        let data = PathBuf::from(data);
        if scan.homes.iter().any(|home| home.local && data.starts_with(&home.path)) {
            profiles.push(Location {
                path: data.join("com.epicgames.eglv2"),
                os: Os::host(),
                local: true,
                client: "Epic v2".into(),
                drive_c: None,
            });
        }
    }
    for prefix in &scan.prefixes {
        for user in discovery::children(&prefix.path.join("drive_c/users")) {
            profiles.push(Location {
                path: user.join("AppData/Local/com.epicgames.eglv2"),
                ..prefix.clone()
            });
        }
    }
    let mut seen = BTreeSet::new();
    for profile in profiles {
        if !seen.insert(epic::key(&profile.path)) {
            continue;
        }
        let cache =
            discovery::json(&profile.path.join("cache/prod/catalog-cache.json")).unwrap_or_default();
        let accounts_dir = profile.path.join("cache/prod/account");
        let accounts_source = epic::key(&accounts_dir);
        let accounts = discovery::children(&accounts_dir);
        if profile.local && profile.path.is_dir() && accounts.is_empty() {
            scan.verified.insert(accounts_source.clone());
        }
        for account in accounts {
            let library_path = account.join("library-cache.json");
            file(scan, &library_path, |scan| {
                scan.verified.insert(accounts_source.clone());
                read_library(scan, &profile, &account, &accounts_source, &cache, custom_path)
            });
        }
        let path = profile.path.join("installations.jsonl");
        file(scan, &path, |scan| {
            read_installations(scan, &profile, &cache, custom_path)
        });
    }
}

fn app_uri_token(namespace: &str, item_id: &str, id: &str) -> String {
    format!(
        "{}%3A{}%3A{}",
        catalog::encode(namespace),
        catalog::encode(item_id),
        catalog::encode(id)
    )
}

fn store_page_for(title: &str, meta: Option<&serde_json::Value>) -> GameAction {
    if let Some(slug) = meta.and_then(|m| text(m, "productSlug").or_else(|| text(m, "urlSlug"))) {
        return catalog::url(
            "Epic v2",
            format!("https://store.epicgames.com/p/{}", catalog::encode(slug)),
        );
    }
    catalog::url(
        "Epic v2",
        format!(
            "https://store.epicgames.com/browse?q={}",
            catalog::encode(title)
        ),
    )
}

fn read_library(
    scan: &mut Scan<'_>,
    profile: &Location,
    account: &Path,
    source: &str,
    cache: &serde_json::Value,
    custom_path: Option<&Path>,
) -> Result<(), String> {
    let library_path = account.join("library-cache.json");
    let data = discovery::json(&library_path)?;
    let availability =
        discovery::json(&account.join("platform-availability-cache.json")).unwrap_or_default();
    let statuses = availability.get("statuses");
    for row in data
        .get("items")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        if row.get("owned").and_then(|v| v.as_bool()) == Some(false) {
            continue;
        }
        if let Some(kind) = text(row, "recordType")
            && !kind.eq_ignore_ascii_case("APPLICATION")
        {
            continue;
        }
        let Some(app_id) = row.get("appId") else {
            continue;
        };
        let Some(namespace) = text(app_id, "namespaceId") else {
            continue;
        };
        let Some(item_id) = text(app_id, "itemId") else {
            continue;
        };
        let Some(id) = text(app_id, "appName") else {
            continue;
        };
        if ["ue", "steam", "xbox"].contains(&namespace.to_ascii_lowercase().as_str()) {
            continue;
        }
        let meta = cache
            .get("items")
            .and_then(|v| v.get(item_id))
            .and_then(|v| v.get("item"));
        if meta.is_some_and(|m| !epic::is_game(m)) {
            let mut excluded = catalog::entry("epic_v2", id, id, vec![], &source);
            excluded.is_game = Some(false);
            catalog::merge(&mut scan.games, excluded);
            continue;
        }
        let title = meta.and_then(|m| text(m, "title")).unwrap_or(id);
        let rel_key = format!("{namespace}:{item_id}:{id}");
        if let Some(status) = statuses
            .and_then(|s| s.get(&rel_key))
            .and_then(|v| text(v, "status"))
            && status.eq_ignore_ascii_case("unavailable")
        {
            continue;
        }
        let mut game = catalog::entry("epic_v2", id, title, vec![], &source);
        game.in_library = true;
        game.client = "Epic v2".into();
        game.cover = meta.and_then(image);
        game.store_page = Some(store_page_for(title, meta));
        catalog::add_os(&mut game.client_os, profile.os);
        if profile.local && (profile.drive_c.is_none() || cfg!(windows)) {
            let app = app_uri_token(namespace, item_id, id);
            let uri = format!("com.epicgames.launcher://apps/{app}?action=installer");
            let action = epic_v2::action_for_uri(&uri, custom_path);
            game.install = Some(action.clone());
            game.library = Some(action);
        }
        catalog::merge(&mut scan.games, game);
    }
    Ok(())
}

fn read_installations(
    scan: &mut Scan<'_>,
    profile: &Location,
    cache: &serde_json::Value,
    custom_path: Option<&Path>,
) -> Result<(), String> {
    let source = epic::key(&profile.path.join("installations.jsonl"));
    let content = steam::read_text(&profile.path.join("installations.jsonl"))?;
    let mut expected = None;
    let mut records = 0_u64;
    let mut active: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    let mut anonymous = Vec::new();
    for line in content.lines().filter(|l| !l.trim().is_empty()) {
        let row: serde_json::Value = serde_json::from_str(line)
            .map_err(|_| "Incomplete Epic v2 installation journal")?;
        if row.get("entries").is_some() && row.get("installationId").is_none() {
            expected = row.get("entries").and_then(|v| v.as_u64());
            continue;
        }
        records += 1;
        if let Some(install_id) = text(&row, "installationId") {
            if row.get("deleted").and_then(|v| v.as_bool()) == Some(true) {
                active.remove(install_id);
            } else {
                active.insert(install_id.to_owned(), row);
            }
        } else {
            anonymous.push(row);
        }
    }
    if expected.is_some_and(|n| records < n) {
        return Err("Epic v2 is rewriting its journal; previous records retained".into());
    }
    for row in active.values().chain(&anonymous) {
        // Epic v2 aggregates Steam/Xbox too. Only its own artifact records belong here.
        let Some(id) = text(row, "artifactId") else {
            continue;
        };
        let Some(namespace) = text(row, "namespace") else {
            continue;
        };
        if ["ue", "steam", "xbox"].contains(&namespace.to_ascii_lowercase().as_str())
            || text(row, "provider").is_some_and(|p| !p.eq_ignore_ascii_case("epic"))
        {
            continue;
        }
        let item_id = text(row, "itemId").ok_or("Epic v2 record has no catalog item")?;
        let meta = cache
            .get("items")
            .and_then(|v| v.get(item_id))
            .and_then(|v| v.get("item"));
        if meta.is_some_and(|m| !epic::is_game(m)) {
            let mut excluded = catalog::entry("epic_v2", id, id, vec![], &source);
            excluded.is_game = Some(false);
            catalog::merge(&mut scan.games, excluded);
            continue;
        }
        let title = meta
            .and_then(|m| text(m, "title"))
            .or_else(|| text(row, "displayName"))
            .unwrap_or(id);
        let raw = text(row, "dir").ok_or("Epic v2 record has no directory")?;
        let path = discovery::resolve(raw, profile, scan.report)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or(raw.into());
        let ready = row.get("complete").and_then(|v| v.as_bool()) == Some(true)
            && text(row, "installationId").is_some_and(|id| {
                PathBuf::from(&path)
                    .join(".egstore")
                    .join(format!("{id}.manifest"))
                    .is_file()
            });
        let mut install = catalog::install(&source, path, profile.os, ready);
        if !profile.local && discovery::resolve(raw, profile, scan.report).is_none() {
            install.state = "unavailable".into();
        }
        let mut game = catalog::entry("epic_v2", id, title, vec![install], &source);
        game.in_library = true;
        game.client = "Epic v2".into();
        game.cover = meta.and_then(image);
        game.store_page = Some(store_page_for(title, meta));
        catalog::add_os(&mut game.client_os, profile.os);
        let app = app_uri_token(namespace, item_id, id);
        if profile.local && (profile.drive_c.is_none() || cfg!(windows)) {
            if catalog::local(&game.installations) {
                let uri = format!("com.epicgames.launcher://apps/{app}?action=launch&silent=true");
                game.launch = Some(epic_v2::action_for_uri(&uri, custom_path));
            }
            let lib_uri = format!("com.epicgames.launcher://apps/{app}?action=installer");
            game.library = Some(epic_v2::action_for_uri(&lib_uri, custom_path));
        }
        catalog::merge(&mut scan.games, game);
    }
    Ok(())
}
