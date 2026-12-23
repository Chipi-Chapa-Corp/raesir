mod epic_beta;
mod gog;
mod third_party;
mod ubisoft;
mod wargaming;
mod xbox;
use crate::{
    catalog,
    discovery::{self, Location},
    model::*,
};
use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
};
pub(crate) use ubisoft::cached_cover as ubisoft_cover;
pub(crate) use ubisoft::hydrate_game_pass;
pub(crate) use wargaming::steam_app as wargaming_steam_app;
pub(crate) use wargaming::store_url as wargaming_store_url;

struct UndoEntry {
    index: usize,
    previous: LibraryGame,
}

pub struct Scan<'a> {
    pub report: &'a Report,
    pub homes: Vec<Location>,
    pub prefixes: Vec<Location>,
    pub roots: Vec<Location>,
    pub games: Vec<LibraryGame>,
    pub verified: BTreeSet<String>,
    pub warnings: Vec<String>,
    game_index: HashMap<String, usize>,
    undo: Option<Vec<UndoEntry>>,
    undo_base: usize,
}

impl<'a> Scan<'a> {
    pub fn new(
        report: &'a Report,
        homes: Vec<Location>,
        prefixes: Vec<Location>,
        roots: Vec<Location>,
        games: Vec<LibraryGame>,
    ) -> Self {
        let game_index = games
            .iter()
            .enumerate()
            .map(|(i, g)| (g.key.clone(), i))
            .collect();
        Self {
            report,
            homes,
            prefixes,
            roots,
            games,
            verified: BTreeSet::new(),
            warnings: vec![],
            game_index,
            undo: None,
            undo_base: 0,
        }
    }

    fn ensure_index(&mut self) {
        if self.game_index.len() != self.games.len() {
            self.game_index.clear();
            self.game_index.reserve(self.games.len());
            for (i, g) in self.games.iter().enumerate() {
                self.game_index.insert(g.key.clone(), i);
            }
        }
    }

    fn record_undo(&mut self, index: usize) {
        if index < self.undo_base
            && let Some(undo) = self.undo.as_mut()
            && !undo.iter().any(|u| u.index == index)
        {
            undo.push(UndoEntry {
                index,
                previous: self.games[index].clone(),
            });
        }
    }

    pub fn merge(&mut self, incoming: LibraryGame) {
        self.ensure_index();
        if let Some(&idx) = self.game_index.get(&incoming.key) {
            self.record_undo(idx);
            catalog::merge_into(&mut self.games[idx], incoming);
        } else {
            let idx = self.games.len();
            self.game_index.insert(incoming.key.clone(), idx);
            self.games.push(incoming);
        }
    }

    pub(super) fn rename_game(
        &mut self,
        old_key: &str,
        new_key: String,
        edit: impl FnOnce(&mut LibraryGame),
    ) {
        self.ensure_index();
        let Some(&idx) = self.game_index.get(old_key) else {
            return;
        };
        self.record_undo(idx);
        self.game_index.remove(old_key);
        self.games[idx].key = new_key.clone();
        edit(&mut self.games[idx]);
        self.game_index.insert(new_key, idx);
    }
}

pub fn scan(
    options: &ScanOptions,
    report: &Report,
    previous: Option<&Report>,
    prefixes: Vec<Location>,
) -> (Vec<LibraryGame>, Vec<String>) {
    scan_with_locations(
        options,
        report,
        previous,
        discovery::roots(report),
        discovery::homes(report),
        prefixes,
    )
}

pub(crate) fn scan_with_locations(
    options: &ScanOptions,
    report: &Report,
    previous: Option<&Report>,
    roots: Vec<Location>,
    homes: Vec<Location>,
    prefixes: Vec<Location>,
) -> (Vec<LibraryGame>, Vec<String>) {
    let mut scan = Scan::new(report, homes, prefixes, roots, catalog::from_report(report));
    let epic_v2_path = options
        .provider_paths
        .get("epic_v2")
        .map(Path::new);
    let gog_path = options
        .provider_paths
        .get("gog")
        .map(Path::new);
    let data_dir = options.data_dir.as_deref().map(Path::new);
    epic_beta::scan(&mut scan, epic_v2_path);
    gog::scan(&mut scan, data_dir, gog_path);
    ubisoft::scan(&mut scan);
    xbox::scan(&mut scan);
    wargaming::scan(&mut scan);
    third_party::scan(&mut scan);
    if let Some(previous) = previous {
        retain(&mut scan, previous);
    }
    // Keep package classifications until the store catalogs are reconciled.
    scan.games.retain(catalog::valid_listing);
    scan.games
        .sort_by_cached_key(|g| (g.title.to_lowercase(), g.key.clone()));
    (scan.games, scan.warnings)
}

pub fn file(
    scan: &mut Scan<'_>,
    path: &Path,
    read: impl FnOnce(&mut Scan<'_>) -> Result<(), String>,
) {
    if !path.exists() {
        return;
    }
    let prev_undo = scan.undo.take();
    let prev_base = scan.undo_base;
    let base_len = scan.games.len();
    scan.undo_base = base_len;
    scan.undo = Some(Vec::new());
    let result = read(scan);
    let undo = scan.undo.take().unwrap_or_default();
    scan.undo = prev_undo;
    scan.undo_base = prev_base;
    match result {
        Ok(()) => {
            if let Some(outer) = scan.undo.as_mut() {
                for entry in undo {
                    if entry.index < scan.undo_base
                        && !outer.iter().any(|u| u.index == entry.index)
                    {
                        outer.push(entry);
                    }
                }
            }
            scan.verified.insert(crate::epic::key(path));
        }
        Err(e) => {
            for removed in scan.games.drain(base_len..) {
                scan.game_index.remove(&removed.key);
            }
            for entry in undo {
                let current_key = &scan.games[entry.index].key;
                if current_key != &entry.previous.key {
                    scan.game_index.remove(current_key);
                    scan.game_index
                        .insert(entry.previous.key.clone(), entry.index);
                }
                scan.games[entry.index] = entry.previous;
            }
            scan.warnings.push(format!("{}: {e}", path.display()));
        }
    }
}

pub fn text<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    v.get(key)?.as_str().filter(|s| !s.trim().is_empty())
}

pub fn image(v: &serde_json::Value) -> Option<String> {
    for key in ["art_cover", "coverUrl", "boxArt", "imageUrl", "cover"] {
        if let Some(value) = text(v, key) {
            return Some(value.into());
        }
    }
    let meta = v.get("metadata").unwrap_or(v);
    let images = meta.get("keyImages")?.as_array()?;
    images
        .iter()
        .find(|v| text(v, "type") == Some("DieselGameBoxTall"))
        .or_else(|| images.first())
        .and_then(|v| text(v, "url"))
        .map(str::to_owned)
}

fn retain(scan: &mut Scan<'_>, previous: &Report) {
    let core: BTreeSet<_> = previous
        .games
        .iter()
        .flat_map(|g| &g.installations)
        .chain(previous.epic.games.iter().flat_map(|g| &g.installations))
        .chain(previous.ea.games.iter().flat_map(|g| &g.installations))
        .map(|i| (&i.library, &i.path))
        .collect();
    for old in &previous.catalog {
        if matches!(old.store.as_str(), "sideload" | "emulated") {
            continue;
        }
        let mut game = old.clone();
        game.installations.retain(|i| {
            !core.contains(&(&i.library, &i.path)) && !scan.verified.contains(&i.library)
        });
        let source_verified = scan.verified.contains(&old.source)
            || (old.store == "epic_v2"
                && scan.verified.iter().any(|verified| {
                    old.source.starts_with(verified)
                        && matches!(old.source.as_bytes().get(verified.len()), Some(b'/' | b'\\'))
                }));
        let membership = old.in_library
            && !["steam", "epic", "ea"].contains(&old.source.as_str())
            && !source_verified;
        if game.installations.is_empty() && !membership {
            continue;
        }
        if !membership {
            game.client_os.clear();
            for install in &game.installations {
                catalog::add_os(&mut game.client_os, install.os);
            }
        }
        for i in &mut game.installations {
            i.state = "unavailable".into();
        }
        game.in_library = membership;
        game.launch = None;
        game.library = None;
        game.install = None;
        game.uninstall = None;
        scan.merge(game);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn report() -> Report {
        crate::steam::scan_sources(
            &[],
            &[],
            &[],
            &OwnedLibrary::default(),
            None,
            vec![],
            vec![],
        )
    }
    fn fixture<'a>(report: &'a Report, path: &Path) -> Scan<'a> {
        Scan::new(
            report,
            vec![Location {
                path: path.into(),
                os: Os::Linux,
                local: true,
                client: String::new(),
                drive_c: None,
            }],
            vec![],
            vec![],
            vec![],
        )
    }
    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    #[test]
    fn preview_reads_native_journal_and_excludes_aggregated_stores() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join(".local/share/com.epicgames.eglv2");
        let payload = dir.path().join("payload");
        write(&payload.join(".egstore/fixture.manifest"), "fixture");
        let journal = format!(
            "{}\n{}\n{}\n",
            serde_json::json!({"version":1,"entries":2}),
            serde_json::json!({"installationId":"fixture","artifactId":"epic-fixture","namespace":"namespace","itemId":"catalog-id","complete":true,"dir":payload}),
            serde_json::json!({"installationId":"aggregate","artifactId":"steam-game","namespace":"steam","itemId":"100","complete":true,"dir":payload})
        );
        write(&profile.join("installations.jsonl"), &journal);
        write(
            &profile.join("cache/prod/catalog-cache.json"),
            r#"{"items":{"catalog-id":{"item":{"title":"Preview fixture","productSlug":"fixture","keyImages":[{"type":"DieselGameBoxTall","url":"https://example.com/cover.jpg"}]}}}}"#,
        );
        let report = report();
        let mut scan = fixture(&report, dir.path());
        epic_beta::scan(&mut scan, None);
        assert!(scan.warnings.is_empty(), "{:?}", scan.warnings);
        assert_eq!(scan.games.len(), 1);
        let game = &scan.games[0];
        assert_eq!(game.store, "epic_v2");
        assert_eq!(game.client, "Epic v2");
        assert_eq!(game.title, "Preview fixture");
        assert_eq!(game.installations[0].state, "installed");
        assert!(game.launch.is_some());
        assert!(
            matches!(game.store_page.as_ref().unwrap().target, ActionTarget::Url { ref url } if url.ends_with("/p/fixture"))
        );
        write(&profile.join("installations.jsonl"), &(journal + "{broken"));
        let mut scan = fixture(&report, dir.path());
        epic_beta::scan(&mut scan, None);
        assert!(scan.games.is_empty());
        assert_eq!(scan.warnings.len(), 1);
    }

    #[test]
    fn preview_replays_appended_journal_entries_and_tombstones() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join(".local/share/com.epicgames.eglv2");
        let kept = dir.path().join("kept");
        let removed = dir.path().join("removed");
        write(&kept.join(".egstore/keep-id.manifest"), "manifest");
        write(&removed.join(".egstore/gone-id.manifest"), "manifest");
        let journal = format!(
            "{}\n{}\n{}\n{}\n{}\n",
            serde_json::json!({"version":1,"entries":0}),
            serde_json::json!({"installationId":"keep-id","artifactId":"Fortnite","namespace":"fn","itemId":"item-keep","complete":false,"dir":kept}),
            serde_json::json!({"installationId":"keep-id","artifactId":"Fortnite","namespace":"fn","itemId":"item-keep","complete":true,"dir":kept}),
            serde_json::json!({"installationId":"gone-id","artifactId":"Removed","namespace":"ns","itemId":"item-gone","complete":true,"dir":removed}),
            serde_json::json!({"installationId":"gone-id","deleted":true,"writtenAt":"2026-12-05T23:05:00Z"}),
        );
        write(&profile.join("installations.jsonl"), &journal);
        let report = report();
        let mut scan = fixture(&report, dir.path());
        epic_beta::scan(&mut scan, None);
        assert!(scan.warnings.is_empty(), "{:?}", scan.warnings);
        assert_eq!(scan.games.len(), 1);
        assert_eq!(scan.games[0].id, "Fortnite");
        assert_eq!(scan.games[0].installations[0].state, "installed");

        let truncated = format!(
            "{}\n{}\n",
            serde_json::json!({"version":1,"entries":2}),
            serde_json::json!({"installationId":"keep-id","artifactId":"Fortnite","namespace":"fn","itemId":"item-keep","complete":true,"dir":kept}),
        );
        write(&profile.join("installations.jsonl"), &truncated);
        let mut scan = fixture(&report, dir.path());
        epic_beta::scan(&mut scan, None);
        assert!(scan.games.is_empty());
        assert_eq!(scan.warnings.len(), 1);
    }

    #[test]
    fn epic_v2_imports_owned_library_from_flatpak_profile() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join(".var/app/com.epicgames.eglv2/data/com.epicgames.eglv2");
        write(
            &profile.join("cache/prod/catalog-cache.json"),
            r#"{"items":{"item-1":{"item":{"title":"Fortnite","productSlug":"fortnite","keyImages":[{"type":"DieselGameBoxTall","url":"https://example.com/fn.jpg"}]}}}}"#,
        );
        write(
            &profile.join("cache/prod/account/acct-1/library-cache.json"),
            r#"{"items":[{"appId":{"namespaceId":"fn","itemId":"item-1","appName":"Fortnite"},"recordType":"APPLICATION","owned":true}]}"#,
        );
        let report = report();
        let mut scan = fixture(&report, dir.path());
        epic_beta::scan(&mut scan, None);
        assert!(scan.warnings.is_empty(), "{:?}", scan.warnings);
        assert_eq!(scan.games.len(), 1);
        let game = &scan.games[0];
        assert_eq!(game.store, "epic_v2");
        assert_eq!(game.title, "Fortnite");
        assert!(game.in_library);
        assert!(game.installations.is_empty());
        assert!(game.library.is_some());
    }

    #[test]
    fn epic_v2_sign_out_clears_previous_account_membership_including_legacy_sources() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join(".local/share/com.epicgames.eglv2");
        let legacy_src = profile.join("cache/prod/account/acct-1/library-cache.json");
        write(
            &profile.join("cache/prod/catalog-cache.json"),
            r#"{"items":{"item-1":{"item":{"title":"Fortnite","productSlug":"fortnite"}}}}"#,
        );
        write(
            &legacy_src,
            r#"{"items":[{"appId":{"namespaceId":"fn","itemId":"item-1","appName":"Fortnite"},"recordType":"APPLICATION","owned":true}]}"#,
        );
        let mut previous = report();
        let mut scan1 = fixture(&previous, dir.path());
        epic_beta::scan(&mut scan1, None);
        assert_eq!(scan1.games.len(), 1);
        let mut legacy_game = scan1.games[0].clone();
        legacy_game.key = "epic_v2:LegacyApp".into();
        legacy_game.id = "LegacyApp".into();
        legacy_game.source = crate::epic::key(&legacy_src);
        previous.catalog = vec![scan1.games[0].clone(), legacy_game];

        fs::remove_dir_all(profile.join("cache/prod/account")).unwrap();
        let mut scan2 = fixture(&previous, dir.path());
        epic_beta::scan(&mut scan2, None);
        retain(&mut scan2, &previous);
        assert!(scan2.games.is_empty(), "{:?}", scan2.games);
    }
    #[test]
    fn xbox_imports_only_game_entitlements_and_uses_nexus_internal_id() {
        let dir = tempfile::tempdir().unwrap();
        let payload = dir.path().join("game");
        fs::create_dir(&payload).unwrap();
        write(
            &dir.path().join(".local/state/ferestre/library.json"),
            r#"{"items":[{"productId":"9NTESTGAME01","productType":"Game","status":"Active"},{"productId":"9NTESTAPP001","productType":"Application","status":"Active"},{"productId":"9NTESTGAME02","productType":"Game","status":"Revoked"}]}"#,
        );
        let profile = dir.path().join(".config/xodus-nexus");
        write(
            &profile.join("shortcuts/launch-game"),
            "fixture, never executed",
        );
        write(&profile.join("launcher-state.json"), &serde_json::json!({"games":[{"id":"0123456789abcdef","storeId":"9NTESTGAME01","title":"Nexus fixture","path":payload,"installState":"ready"}]}).to_string());
        let report = report();
        let mut scan = fixture(&report, dir.path());
        xbox::scan(&mut scan);
        assert!(scan.warnings.is_empty(), "{:?}", scan.warnings);
        assert_eq!(scan.games.len(), 1);
        let game = &scan.games[0];
        assert_eq!(game.title, "Nexus fixture");
        assert!(game.in_library);
        assert!(
            matches!(game.launch.as_ref().unwrap().target, ActionTarget::Command { ref args, .. } if args == &["0123456789abcdef"])
        );
    }

    #[test]
    #[cfg(unix)]
    fn ferestre_only_reports_account_read_errors_for_known_profiles() {
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(".config", dir.path().join(".config")).unwrap();
        let report = report();
        let mut scan = fixture(&report, dir.path());
        scan.homes[0].local = false;

        xbox::scan(&mut scan);
        assert!(scan.warnings.is_empty());

        fs::create_dir_all(dir.path().join(".local/state/ferestre")).unwrap();
        xbox::scan(&mut scan);
        assert_eq!(scan.warnings.len(), 1);
        assert!(scan.warnings[0].contains("account-roles.json"));
        assert!(scan.games.is_empty());
    }

    #[test]
    fn ferestre_imports_only_the_selected_store_account_and_forgets_previous_grants() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join(".local/state/ferestre");
        let roles = dir.path().join(".config/ferestre/account-roles.json");
        let store = "a".repeat(32);
        let player = "b".repeat(32);
        let save_roles = |store: &str| {
            write(
                &roles,
                &serde_json::json!({"store":store,"player":player,"generation":1}).to_string(),
            );
        };
        for (folder, id) in [
            (state.clone(), "9NTESTGAME01"),
            (state.join("accounts").join(&store), "9NTESTGAME02"),
            (state.join("accounts").join(&player), "9NTESTGAME03"),
        ] {
            write(
                &folder.join("library.json"),
                &serde_json::json!({"items":[{"productId":id,"productType":"Game","status":"Active"}]})
                    .to_string(),
            );
        }

        save_roles(&store);
        let mut previous = report();
        let mut first = fixture(&previous, dir.path());
        first.homes[0].local = false;
        xbox::scan(&mut first);
        assert!(first.warnings.is_empty());
        assert_eq!(first.games.len(), 1);
        assert_eq!(first.games[0].id, "9NTESTGAME02");
        previous.catalog = first.games;

        save_roles(&player);
        let mut second = fixture(&previous, dir.path());
        second.homes[0].local = false;
        xbox::scan(&mut second);
        retain(&mut second, &previous);
        assert!(second.warnings.is_empty());
        assert_eq!(second.games.len(), 1);
        assert_eq!(second.games[0].id, "9NTESTGAME03");
    }

    #[test]
    fn lost_generic_sources_preserve_foreign_installs_without_resurrecting_removed_core_games() {
        let mut previous = report();
        let dir = tempfile::tempdir().unwrap();
        let native = catalog::install(
            "epic-manifests",
            dir.path().display().to_string(),
            Os::Windows,
            true,
        );
        previous.epic.games.push(EpicGame {
            app_name: "same".into(),
            title: "same".into(),
            native_app: None,
            library_sources: vec![],
            installations: vec![native.clone()],
        });
        let extra = catalog::install(
            "foreign-beta-journal",
            "/foreign/game".into(),
            Os::Windows,
            true,
        );
        previous.catalog.push(catalog::entry(
            "epic",
            "same",
            "Same game",
            vec![native, extra],
            "epic",
        ));
        previous.catalog[0].client_os.push(Os::Linux);
        let report = report();
        let mut scan = fixture(&report, dir.path());
        retain(&mut scan, &previous);
        assert_eq!(scan.games[0].installations.len(), 1);
        assert_eq!(scan.games[0].installations[0].state, "unavailable");
        assert_eq!(scan.games[0].client_os, vec![Os::Windows]);
        assert!(scan.games[0].launch.is_none());
        scan.games.clear();
        scan.verified.insert("foreign-beta-journal".into());
        retain(&mut scan, &previous);
        assert!(scan.games.is_empty());
    }
    #[test]
    fn lutris_matches_store_identity_and_reads_its_own_database_without_mutation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".local/share/lutris/pga.db");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE games (id INTEGER,service TEXT,service_id TEXT,name TEXT,installed INTEGER); INSERT INTO games VALUES (1,'uplay','42','Ubisoft fixture',0),(2,'epic','abc','Epic fixture',0),(3,'gog','1','Excluded',0);").unwrap();
        drop(db);
        let bytes = fs::read(&path).unwrap();
        let report = report();
        let mut scan = fixture(&report, dir.path());
        third_party::scan(&mut scan);
        assert!(scan.warnings.is_empty(), "{:?}", scan.warnings);
        assert_eq!(scan.games.len(), 2);
        assert!(scan.games.iter().any(|g| g.key == "ubisoft:42"));
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn file_rollback_restores_modified_renamed_and_appended_games() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta.json");
        write(&meta, "{}");
        let report = report();
        let mut existing = catalog::entry("ubisoft", "10", "Original", vec![], "src");
        existing.in_library = false;
        let mut scan = Scan::new(&report, vec![], vec![], vec![], vec![existing]);
        file(&mut scan, &meta, |scan| {
            scan.rename_game("ubisoft:10", "ubisoft:20".into(), |g| g.id = "20".into());
            let mut merged = catalog::entry("ubisoft", "20", "Mutated", vec![], "src");
            merged.in_library = true;
            scan.merge(merged);
            scan.merge(catalog::entry("ubisoft", "99", "Added", vec![], "src"));
            Err("simulated parse error".into())
        });
        assert_eq!(scan.warnings.len(), 1);
        assert_eq!(scan.games.len(), 1);
        assert_eq!(scan.games[0].key, "ubisoft:10");
        assert_eq!(scan.games[0].title, "Original");
        assert!(!scan.games[0].in_library);
        let mut follow_up = catalog::entry("ubisoft", "10", "Original", vec![], "src");
        follow_up.in_library = true;
        scan.merge(follow_up);
        assert_eq!(scan.games.len(), 1);
        assert!(scan.games[0].in_library);
    }
}
