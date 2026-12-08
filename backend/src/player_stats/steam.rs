use super::*;
use crate::{platform, steam::userdata};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};

pub(super) fn cached(game: &LibraryGame, report: &Report) -> PlayerStats {
    let mut stats = PlayerStats::default();
    for (id, config) in userdata::account_configs(report) {
        stats.account = id;
        stats.source = "Steam".into();
        if let Some(value) = userdata::read_localconfig(&config)
            && let Some(app) = userdata::apps(&value).and_then(|apps| apps.get(&game.id))
        {
            let history = userdata::play_history(app);
            if let Some(minutes) = history.minutes_played {
                stats.playtime_seconds = Some(
                    stats
                        .playtime_seconds
                        .unwrap_or(0)
                        .max(minutes.saturating_mul(60)),
                );
            }
            if let Some(last) = history.last_played {
                stats.last_played = Some(stats.last_played.unwrap_or(0).max(last));
            }
        }
        if let Some(v) = json(&config.join(format!("librarycache/{}.json", game.id))) {
            let found = parse_cache(&v);
            if found.achievements.len() > stats.achievements.len() {
                stats.achievements = found.achievements;
                stats.total = found.total;
                stats.unlocked_count = found.unlocked_count;
                stats.partial = found.partial;
            }
        }
    }
    stats
}

#[derive(Default)]
struct LocalSchemaInfo {
    hidden: BTreeSet<String>,
    groups: Vec<AchievementGroup>,
    membership: HashMap<String, String>,
}

pub(super) fn apply_local_schema(game: &LibraryGame, report: &Report, stats: &mut PlayerStats) {
    let mut roots = platform::local_sources();
    roots.extend(report.libraries.clone());
    let mut seen = BTreeSet::new();
    for source in roots {
        let mut root = PathBuf::from(source.path);
        if root
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("steamapps"))
        {
            root.pop();
        }
        let path = root.join(format!(
            "appcache/stats/UserGameStatsSchema_{}.bin",
            game.id
        ));
        if !seen.insert(path.clone()) {
            continue;
        }
        let Some(data) = read(&path, 8 * 1024 * 1024) else {
            continue;
        };
        let info = parse_local_schema(&data);
        for achievement in &mut stats.achievements {
            let key = achievement.id.to_ascii_lowercase();
            achievement.hidden |= info.hidden.contains(&key);
            if achievement.group.is_none()
                && let Some(group_id) = info.membership.get(&key)
            {
                achievement.group = Some(group_id.clone());
            }
        }
        if stats.groups.is_empty() && info.groups.len() > 1 {
            stats.groups = info.groups;
        }
    }
}

fn localized_vdf_text(value: &steam_vdf_parser::Value<'_>) -> String {
    if let Some(s) = value.as_str() {
        return s.to_owned();
    }
    let Some(obj) = value.as_obj() else {
        return String::new();
    };
    if let Some(en) = obj.get("english").and_then(|v| v.as_str())
        && !en.is_empty()
    {
        return en.to_owned();
    }
    obj.iter()
        .filter(|(k, _)| *k != "token")
        .find_map(|(_, v)| v.as_str().filter(|s| !s.is_empty()))
        .unwrap_or_default()
        .to_owned()
}

fn parse_local_schema(data: &[u8]) -> LocalSchemaInfo {
    fn visit(value: &steam_vdf_parser::Value<'_>, info: &mut LocalSchemaInfo, depth: usize) {
        if depth > 24 {
            return;
        }
        let Some(object) = value.as_obj() else {
            return;
        };
        if let Some(groups) = object.get("groups").and_then(|v| v.as_obj())
            && info.groups.is_empty()
        {
            let mut parsed: Vec<AchievementGroup> = groups
                .iter()
                .filter(|(id, _)| id.parse::<u32>().is_ok())
                .map(|(id, g)| {
                    let obj = g.as_obj();
                    let name = obj
                        .and_then(|m| m.get("name"))
                        .map(localized_vdf_text)
                        .unwrap_or_default();
                    let order = obj
                        .and_then(|m| m.get("order"))
                        .and_then(|v| v.as_i32().map(i64::from).or_else(|| v.as_str()?.parse().ok()));
                    AchievementGroup {
                        id: id.as_ref().to_owned(),
                        name,
                        order,
                        dlc_app_id: None,
                        archived: false,
                    }
                })
                .collect();
            parsed.sort_by_key(|g| g.order.unwrap_or(0));
            info.groups = parsed;
        }
        if let Some(name) = object.get("name").and_then(|v| v.as_str()) {
            let key = name.to_ascii_lowercase();
            if let Some(hidden) = object.get("display").and_then(|v| v.get("hidden"))
                && (hidden.as_str() == Some("1") || hidden.as_i32() == Some(1))
            {
                info.hidden.insert(key.clone());
            }
            if let Some(gid) = object.get("groupid").and_then(|v| {
                v.as_i32()
                    .map(|n| n.to_string())
                    .or_else(|| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
            }) {
                info.membership.insert(key, gid);
            }
        }
        for (_, child) in object.iter() {
            visit(child, info, depth + 1);
        }
    }
    let mut info = LocalSchemaInfo::default();
    if let Ok(schema) = steam_vdf_parser::parse_shortcuts(data)
        && let Some(root) = schema.as_obj()
    {
        for (_, value) in root.iter() {
            visit(value, &mut info, 0);
        }
    }
    info
}

#[derive(Default)]
struct CommunitySets {
    groups: Vec<AchievementGroup>,
    membership: HashMap<String, String>,
    hidden: BTreeSet<String>,
    archived: BTreeSet<String>,
}

fn ssr_data(html: &str) -> Option<Value> {
    let start = html.find("id=\"valve-ssr-data\"")?;
    let open = start + html[start..].find('>')? + 1;
    let close = open + html[open..].find("</script>")?;
    serde_json::from_str(&html[open..close]).ok()
}

fn parse_community_sets(html: &str) -> Option<CommunitySets> {
    let doc = ssr_data(html)?;
    let queries: Value =
        serde_json::from_str(doc.pointer("/renderContext/queryData")?.as_str()?).ok()?;
    let schema = queries.get("queries")?.as_array()?.iter().find_map(|q| {
        let key = q.get("queryKey")?.as_array()?;
        let is_schema = key.first()?.as_str() == Some("achievements")
            && matches!(key.get(2)?.as_str(), Some("schema_v2" | "schema"));
        is_schema.then(|| q.pointer("/state/data")).flatten()
    })?;
    let mut sets = CommunitySets::default();
    for g in schema.get("groups")?.as_array()? {
        let id = g.get("id").and_then(Value::as_i64).map(|n| n.to_string());
        let archived_group = g.get("archived").and_then(Value::as_bool).unwrap_or(false);
        if let Some(id) = &id {
            sets.groups.push(AchievementGroup {
                id: id.clone(),
                name: g
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                order: g.get("order").and_then(Value::as_i64),
                dlc_app_id: g
                    .get("dlcappid")
                    .and_then(Value::as_u64)
                    .and_then(|d| u32::try_from(d).ok()),
                archived: archived_group,
            });
        }
        for a in g
            .get("achievements")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(api) = a.get("api_name").and_then(Value::as_str) else {
                continue;
            };
            let key = api.to_ascii_lowercase();
            if a.get("archived").and_then(Value::as_bool).unwrap_or(false) || archived_group {
                sets.archived.insert(key);
                continue;
            }
            if a.get("hidden").and_then(Value::as_bool).unwrap_or(false) {
                sets.hidden.insert(key.clone());
            }
            if let Some(id) = &id {
                sets.membership.insert(key, id.clone());
            }
        }
    }
    sets.groups.sort_by_key(|g| g.order.unwrap_or(0));
    Some(sets)
}

fn fetch_community_sets(client: &reqwest::blocking::Client, appid: &str) -> Option<CommunitySets> {
    let mut resp = client
        .get(format!("https://steamcommunity.com/achievements/{appid}"))
        .header("Cookie", "Steam_Language=english")
        .send()
        .ok()?
        .error_for_status()
        .ok()?;
    let html = crate::util::read_limited_text(&mut resp, 4 * 1024 * 1024).ok()??;
    parse_community_sets(&html)
}

fn parse_cache(value: &Value) -> PlayerStats {
    let data = value
        .as_array()
        .into_iter()
        .flatten()
        .find(|pair| pair[0] == "achievements")
        .map(|pair| &pair[1]["data"]);
    let Some(data) = data else {
        return PlayerStats::default();
    };
    let mut achievements = Vec::new();
    let mut ids = BTreeSet::new();
    for key in ["vecHighlight", "vecUnachieved", "vecAchievedHidden"] {
        for a in data[key].as_array().into_iter().flatten() {
            let id = a["strID"].as_str().unwrap_or("");
            if id.is_empty() || !ids.insert(id.to_owned()) {
                continue;
            }
            let min = a["flMinProgress"].as_f64().unwrap_or(0.);
            let max = a["flMaxProgress"].as_f64().unwrap_or(0.);
            achievements.push(Achievement {
                id: id.into(),
                name: a["strName"].as_str().unwrap_or("Hidden achievement").into(),
                description: a["strDescription"].as_str().unwrap_or("").into(),
                icon: a["strImage"].as_str().unwrap_or("").into(),
                unlocked: a["bAchieved"].as_bool().unwrap_or(false),
                hidden: a["bHidden"].as_bool().unwrap_or(key == "vecAchievedHidden"),
                unlocked_at: a["rtUnlocked"].as_u64().filter(|n| *n > 0),
                progress: a["flCurrentProgress"]
                    .as_f64()
                    .filter(|_| max > min)
                    .map(|n| ((n - min) / (max - min)).clamp(0., 1.)),
                rarity: a["flAchieved"]
                    .as_f64()
                    .filter(|n| (0. ..=100.).contains(n)),
                ..Default::default()
            });
        }
    }
    let total = data["nTotal"].as_u64().map(|n| n as usize);
    PlayerStats {
        partial: total.is_some_and(|n| n > achievements.len()),
        total,
        unlocked_count: data["nAchieved"].as_u64().map(|n| n as usize),
        achievements,
        ..Default::default()
    }
}

pub(super) fn refresh(game: &LibraryGame, stats: &mut PlayerStats) -> bool {
    if stats.account.len() != 17
        || !stats.account.bytes().all(|b| b.is_ascii_digit())
        || !game.id.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    let Some(client) = client() else {
        return false;
    };
    let Some(mut response) = client
        .get(format!(
            "https://steamcommunity.com/profiles/{}/stats/{}/?xml=1&l=english",
            stats.account, game.id
        ))
        .send()
        .ok()
        .and_then(|r| r.error_for_status().ok())
    else {
        return false;
    };
    let Ok(Some(bytes)) = crate::util::read_limited_text(&mut response, 4 * 1024 * 1024) else {
        return false;
    };
    let Some(mut achievements) = parse_xml(&bytes) else {
        return false;
    };
    for a in &mut achievements {
        if let Some(old) = stats
            .achievements
            .iter()
            .find(|old| old.id.eq_ignore_ascii_case(&a.id))
        {
            a.rarity = old.rarity;
            a.hidden |= old.hidden;
            a.progress = old.progress;
            a.group = old.group.clone();
        }
    }
    if let Some(sets) = fetch_community_sets(client, &game.id) {
        achievements.retain(|a| !sets.archived.contains(&a.id.to_ascii_lowercase()));
        for a in &mut achievements {
            let key = a.id.to_ascii_lowercase();
            a.hidden |= sets.hidden.contains(&key);
            if let Some(gid) = sets.membership.get(&key) {
                a.group = Some(gid.clone());
            }
        }
        let active_groups: Vec<AchievementGroup> =
            sets.groups.into_iter().filter(|g| !g.archived).collect();
        stats.groups = if active_groups.len() > 1 {
            active_groups
        } else {
            Vec::new()
        };
    }
    // Rarity is public even when account details are private.
    if let Some(v) = client.get(format!("https://api.steampowered.com/ISteamUserStats/GetGlobalAchievementPercentagesForApp/v2/?gameid={}",game.id)).send().ok().and_then(response_json) {
        apply_rarity(&mut achievements,&v);
    }
    stats.total = Some(achievements.len());
    stats.unlocked_count = Some(achievements.iter().filter(|a| a.unlocked).count());
    stats.achievements = achievements;
    stats.partial = false;
    true
}
fn response_json(r: reqwest::blocking::Response) -> Option<Value> {
    super::response(r)
}
fn apply_rarity(achievements: &mut [Achievement], value: &Value) {
    for item in value["achievementpercentages"]["achievements"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let Some(name) = item["name"].as_str() else {
            continue;
        };
        let Some(percent) = number(&item["percent"]).filter(|n| (0. ..=100.).contains(n)) else {
            continue;
        };
        if let Some(a) = achievements
            .iter_mut()
            .find(|a| a.id.eq_ignore_ascii_case(name))
        {
            a.rarity = Some(percent);
        }
    }
}
fn parse_xml(text: &str) -> Option<Vec<Achievement>> {
    let doc = roxmltree::Document::parse(text).ok()?;
    let root = doc.descendants().find(|n| n.has_tag_name("achievements"))?;
    Some(
        root.children()
            .filter(|n| n.has_tag_name("achievement"))
            .filter_map(|a| {
                let field = |key| {
                    a.children()
                        .find(|n| n.has_tag_name(key))
                        .and_then(|n| n.text())
                        .unwrap_or("")
                        .to_owned()
                };
                let id = field("apiname");
                if id.is_empty() {
                    return None;
                }
                let unlocked = a.attribute("closed") == Some("1");
                Some(Achievement {
                    id,
                    name: field("name"),
                    description: field("description"),
                    icon: field(if unlocked { "iconClosed" } else { "iconOpen" }),
                    unlocked,
                    hidden: field("hidden") == "1"
                        || field("name").eq_ignore_ascii_case("Hidden achievement"),
                    unlocked_at: field("unlockTimestamp")
                        .parse::<u64>()
                        .ok()
                        .filter(|n| *n > 0),
                    ..Default::default()
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SteamPlayHistory;
    #[test]
    fn local_binary_schema_supplies_secret_flags_and_groups() {
        let data = b"\x00root\x00\x00groups\x00\x000\x00\x00name\x00\x01english\x00\x00\x08\x02order\x00\x00\x00\x00\x00\x08\x001\x00\x00name\x00\x01english\x00The Pale Reach\x00\x08\x02order\x00\x01\x00\x00\x00\x08\x08\x00bits\x00\x001\x00\x01name\x00SECRET\x00\x02groupid\x00\x01\x00\x00\x00\x00display\x00\x01hidden\x001\x00\x08\x08\x08\x08\x08";
        let info = parse_local_schema(data);
        assert!(info.hidden.contains("secret"));
        assert_eq!(info.groups.len(), 2);
        assert_eq!(info.groups[0].display_title(), "Base Game");
        assert_eq!(info.groups[1].display_title(), "The Pale Reach");
        assert_eq!(info.membership.get("secret").map(String::as_str), Some("1"));
        assert!(parse_local_schema(b"invalid data").hidden.is_empty());
    }

    #[test]
    fn community_ssr_parses_steam_achievement_sets_and_dlc_groups() {
        let schema = serde_json::json!({
            "appid": 1562430,
            "groups": [
                {
                    "id": 0, "name": "", "order": 0, "dlcappid": 0, "archived": false,
                    "achievements": [
                        {"api_name": "BASE_1", "hidden": false, "archived": false},
                        {"api_name": "OLD_1", "hidden": false, "archived": true}
                    ]
                },
                {
                    "id": 2, "name": "The Iron Rig", "order": 2, "dlcappid": 2561450, "archived": false,
                    "achievements": [
                        {"api_name": "DLC_2", "hidden": true, "archived": false}
                    ]
                },
                {
                    "id": 1, "name": "The Pale Reach", "order": 1, "dlcappid": 2561440, "archived": false,
                    "achievements": [
                        {"api_name": "DLC_1", "hidden": false, "archived": false}
                    ]
                }
            ]
        });
        let queries = serde_json::json!({
            "queries": [
                {"queryKey": ["achievements", 1562430, "schema_v2"], "state": {"data": schema}}
            ]
        });
        let ssr = serde_json::json!({"renderContext": {"queryData": queries.to_string()}});
        let html = format!(
            "<html><script type=\"application/json\" id=\"valve-ssr-data\">{ssr}</script></html>"
        );
        let sets = parse_community_sets(&html).unwrap();
        assert_eq!(sets.groups.len(), 3);
        assert_eq!(sets.groups[0].display_title(), "Base Game");
        assert!(!sets.groups[0].is_dlc());
        assert_eq!(sets.groups[1].display_title(), "The Pale Reach");
        assert!(sets.groups[1].is_dlc());
        assert_eq!(sets.groups[2].display_title(), "The Iron Rig");
        assert_eq!(sets.membership.get("base_1").map(String::as_str), Some("0"));
        assert_eq!(sets.membership.get("dlc_1").map(String::as_str), Some("1"));
        assert_eq!(sets.membership.get("dlc_2").map(String::as_str), Some("2"));
        assert!(sets.hidden.contains("dlc_2"));
        assert!(sets.archived.contains("old_1"));

        let stats = PlayerStats {
            groups: sets.groups,
            achievements: vec![
                Achievement { id: "BASE_1".into(), group: Some("0".into()), unlocked: true, ..Default::default() },
                Achievement { id: "DLC_1".into(), group: Some("1".into()), ..Default::default() },
                Achievement { id: "DLC_2".into(), group: Some("2".into()), ..Default::default() },
            ],
            ..Default::default()
        };
        let ordered = stats.by_progress();
        let sections = stats.sections(&ordered);
        assert_eq!(sections.len(), 3);
        assert_eq!(sections[0].group.unwrap().display_title(), "Base Game");
        assert_eq!(sections[1].group.unwrap().display_title(), "The Pale Reach");
        assert_eq!(sections[2].group.unwrap().display_title(), "The Iron Rig");
    }
    #[test]
    fn steam_reads_only_the_selected_account_and_keeps_minutes_as_seconds() {
        let dir = tempfile::tempdir().unwrap();
        let id = "76561197960265770";
        fs::create_dir_all(dir.path().join("config")).unwrap();
        fs::write(
            dir.path().join("config/loginusers.vdf"),
            format!("users {{ {id} {{ MostRecent 0 }} 76561197960265771 {{ MostRecent 1 }} }}"),
        )
        .unwrap();
        let config = dir.path().join("userdata/42/config");
        fs::create_dir_all(&config).unwrap();
        fs::write(
            config.join("localconfig.vdf"),
            "UserLocalConfigStore { Software { Valve { Steam { apps {
                1 { Playtime 90 LastPlayed 1234567890 }
                2 { Playtime 45 LastPlayed invalid }
            } } } } }",
        )
        .unwrap();
        let mut report:Report=serde_json::from_value(serde_json::json!({"host_os":"linux","games":[],"libraries":[{"path":dir.path(),"os":"linux"}],"volumes":[],"warnings":[],"owned_account":id})).unwrap();
        let game = crate::catalog::entry("steam", "1", "", vec![], "");
        let stats = cached(&game, &report);
        assert_eq!(stats.account, id);
        assert_eq!(stats.playtime_seconds, Some(5400));
        report.catalog.push(game.clone());
        report
            .catalog
            .push(crate::catalog::entry("steam", "2", "", vec![], ""));
        userdata::hydrate_play_history(&mut report);
        assert_eq!(
            report.catalog[0].steam_play_history,
            Some(SteamPlayHistory {
                last_played: Some(1234567890),
                minutes_played: Some(90),
            })
        );
        assert_eq!(
            report.catalog[1].steam_play_history,
            Some(SteamPlayHistory {
                last_played: None,
                minutes_played: Some(45),
            })
        );
        let saved = PlayerStats {
            account: id.into(),
            updated: crate::util::unix_now(),
            total: Some(1),
            achievements: vec![Achievement {
                id: "biome_excavation_site".into(),
                name: "Reached Coal Pits".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        fs::write(
            cache_path_version(&game, id, dir.path(), 1),
            serde_json::to_vec(&saved).unwrap(),
        )
        .unwrap();
        let migrated = crate::player_stats::cached(&game, &report, dir.path());
        assert_eq!(migrated.achievements.len(), 1);
        assert_eq!(
            migrated.updated, 0,
            "legacy data must be displayed but refreshed"
        );
        let mut repaired = saved;
        repaired.achievements[0].rarity = Some(72.5);
        fs::write(
            cache_path(&game, id, dir.path()),
            serde_json::to_vec(&repaired).unwrap(),
        )
        .unwrap();
        fs::create_dir_all(config.join("librarycache")).unwrap();
        fs::write(config.join("librarycache/1.json"),serde_json::json!([["achievements",{"data":{"nTotal":1,"vecUnachieved":[{"strID":"BIOME_EXCAVATION_SITE","strName":"Reached Coal Pits"}]}}]]).to_string()).unwrap();
        let complete = crate::player_stats::cached(&game, &report, dir.path());
        assert_eq!(
            complete.achievements[0].rarity,
            Some(72.5),
            "complete local caches still need online rarity enrichment"
        );
        assert_eq!(complete.updated, repaired.updated);
        report.owned_account = Some("76561197960265772".into());
        let stats = cached(&game, &report);
        assert!(stats.account.is_empty());
        assert!(!stats.has_data());
        userdata::hydrate_play_history(&mut report);
        assert!(
            report
                .catalog
                .iter()
                .all(|game| game.steam_play_history.is_none())
        );
    }
    #[test]
    fn global_percentages_match_steam_ids_regardless_of_case() {
        let mut achievements = vec![
            Achievement {
                id: "biome_excavation_site".into(),
                ..Default::default()
            },
            Achievement {
                id: "BEAT_THE_GAME".into(),
                ..Default::default()
            },
            Achievement {
                id: "unknown".into(),
                ..Default::default()
            },
        ];
        apply_rarity(
            &mut achievements,
            &serde_json::json!({"achievementpercentages":{"achievements":[{"name":"BIOME_EXCAVATION_SITE","percent":"72.5"},{"name":"beat_the_game","percent":10.0},{"name":"unknown","percent":"invalid"}]}}),
        );
        assert_eq!(achievements[0].rarity, Some(72.5));
        assert_eq!(achievements[1].rarity, Some(10.));
        assert_eq!(achievements[2].rarity, None);
    }
    #[test]
    fn steam_cache_is_partial_and_xml_supplies_the_full_set() {
        let v = serde_json::json!([["achievements",{"data":{"nTotal":3,"vecHighlight":[{"strID":"a","strName":"A","bAchieved":true,"flAchieved":1.2}],"vecUnachieved":[{"strID":"b","strName":"B","flMinProgress":0,"flMaxProgress":10,"flCurrentProgress":6}],"vecAchievedHidden":[{"strID":"a"}]}}]]);
        let s = parse_cache(&v);
        assert!(s.partial);
        assert_eq!(s.achievements.len(), 2);
        assert_eq!(s.achievements[1].progress, Some(0.6));
        assert!(parse_xml("<response><error>Private</error></response>").is_none());
        let a=parse_xml("<playerstats><achievements><achievement closed=\"1\"><apiname>A</apiname><name>Win</name><unlockTimestamp>100</unlockTimestamp></achievement></achievements></playerstats>").unwrap();
        assert!(a[0].unlocked);
        assert_eq!(a[0].unlocked_at, Some(100));
    }
}
