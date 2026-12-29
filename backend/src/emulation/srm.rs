use super::{
    catalog::{LaunchKind, definition, guess_definition_id},
    detect::{DetectEnv, SystemEnv},
    glob::RomGlob,
};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SrmParser {
    pub title: String,
    pub definition_id: String,
    pub profile_id: String,
    pub emulator_name: String,
    pub platform_name: String,
    pub executable: String,
    pub launch_kind: LaunchKind,
    pub flatpak_id: Option<String>,
    pub args_template: String,
    pub rom_directory: String,
    pub rom_glob: String,
    pub extensions: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SrmScan {
    pub config_path: String,
    pub parsers: Vec<SrmParser>,
    pub skipped: usize,
    pub errors: Vec<String>,
}

pub fn default_config_paths(env: &dyn DetectEnv) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let Some(home) = env.home() else {
        return paths;
    };
    if cfg!(windows) {
        let appdata = env
            .env_var("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Roaming"));
        paths.push(appdata.join("steam-rom-manager/userData/userConfigurations.json"));
        return paths;
    }
    let config = if Path::new("/.flatpak-info").is_file() {
        env.env_var("HOST_XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
    } else {
        env.env_var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
    };
    paths.push(config.join("steam-rom-manager/userData/userConfigurations.json"));
    paths.push(
        home.join(".var/app/com.steamgriddb.steam-rom-manager/config/steam-rom-manager/userData/userConfigurations.json"),
    );
    paths
}

pub fn find_config_file(env: &dyn DetectEnv) -> Option<PathBuf> {
    default_config_paths(env)
        .into_iter()
        .find(|path| env.is_file(path))
}

pub fn load_config(path: &Path) -> Result<SrmScan, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    parse_config_json(&path.to_string_lossy(), &text)
}

pub fn translate_srm_args(raw: &str) -> (String, Vec<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ("{ImagePath}".into(), Vec::new());
    }
    let mut out = String::with_capacity(trimmed.len());
    let mut unresolved = Vec::new();
    let mut rest = trimmed;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let token = &after[..end];
        let lower = token.to_ascii_lowercase();
        let replacement = match lower.as_str() {
            "filepath" => Some("{ImagePath}"),
            "filename" => Some("{ImageName}"),
            "filewithoutext" | "filenamenoext" => Some("{ImageNameNoExt}"),
            "filedir" | "dir" => Some("{ImageDir}"),
            "exedir" => Some("{EmulatorDir}"),
            "title" => Some("{Name}"),
            "/" => Some(std::path::MAIN_SEPARATOR_STR),
            _ if lower.starts_with("os:") => {
                let parts: Vec<&str> = token[3..].split('|').collect();
                match parts.as_slice() {
                    [win, _mac, linux] => {
                        if cfg!(windows) {
                            Some(*win)
                        } else {
                            Some(*linux)
                        }
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(rep) = replacement {
            out.push_str(rep);
        } else {
            let full = format!("${{{token}}}");
            if !unresolved.contains(&full) {
                unresolved.push(full.clone());
            }
            out.push_str(&full);
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    (out, unresolved)
}

fn parse_launch(raw_exe: &str, raw_args: &str) -> (LaunchKind, String, Option<String>, String, Vec<String>) {
    let exe = raw_exe.trim();
    let (translated, unresolved) = translate_srm_args(raw_args);
    let exe_name = Path::new(exe)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(exe);
    if !cfg!(windows) && exe_name.eq_ignore_ascii_case("flatpak") {
        let mut parts = translated.splitn(3, char::is_whitespace);
        if parts.next() == Some("run")
            && let Some(app_id) = parts
                .next()
                .filter(|id| id.contains('.') && !id.starts_with('-'))
        {
            let rest = parts
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("{ImagePath}");
            return (
                LaunchKind::Flatpak,
                "flatpak".into(),
                Some(app_id.to_owned()),
                rest.to_owned(),
                unresolved,
            );
        }
    }
    (LaunchKind::Native, exe.to_owned(), None, translated, unresolved)
}

fn clean_category(val: &Value) -> Option<String> {
    let raw = match val {
        Value::String(s) => s.as_str(),
        Value::Array(arr) => arr.first().and_then(Value::as_str)?,
        _ => return None,
    };
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("${")
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or(trimmed)
        .trim();
    (!stripped.is_empty()).then(|| stripped.to_owned())
}

fn guess_profile(def_id: &str, category: Option<&str>, rom_dir: &str, title: &str) -> (String, String, Vec<String>) {
    let hint = format!(
        "{} {} {}",
        category.unwrap_or(""),
        Path::new(rom_dir)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(""),
        title
    )
    .to_ascii_lowercase();

    if let Some(def) = definition(def_id)
        && def.id != "custom"
    {
        if def.profiles.len() == 1 {
            let p = &def.profiles[0];
            return (
                p.id.into(),
                p.platform_name.into(),
                p.extensions.iter().map(|s| (*s).to_owned()).collect(),
            );
        }
        if let Some(p) = def.profiles.iter().find(|p| {
            hint.contains(&p.id.to_ascii_lowercase())
                || hint.contains(&p.name.to_ascii_lowercase())
                || hint.contains(&p.platform_name.to_ascii_lowercase())
        }) {
            return (
                p.id.into(),
                p.platform_name.into(),
                p.extensions.iter().map(|s| (*s).to_owned()).collect(),
            );
        }
        let first = &def.profiles[0];
        return (
            first.id.into(),
            first.platform_name.into(),
            first.extensions.iter().map(|s| (*s).to_owned()).collect(),
        );
    }

    (
        "custom".into(),
        category.unwrap_or("Emulated").to_owned(),
        Vec::new(),
    )
}

pub fn parse_config_json(config_path: &str, text: &str) -> Result<SrmScan, String> {
    let doc: Value = serde_json::from_str(text)
        .map_err(|e| format!("Invalid Steam ROM Manager configuration: {e}"))?;
    let entries = doc
        .as_array()
        .or_else(|| doc.get("userConfigurations").and_then(Value::as_array))
        .ok_or("Expected a Steam ROM Manager parser array")?;

    let env = SystemEnv;
    let mut scan = SrmScan {
        config_path: config_path.to_owned(),
        ..Default::default()
    };

    for entry in entries {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        if obj.get("disabled").and_then(Value::as_bool).unwrap_or(false) {
            scan.skipped += 1;
            continue;
        }
        let parser_type = obj.get("parserType").and_then(Value::as_str).unwrap_or("");
        if !parser_type.eq_ignore_ascii_case("glob") {
            scan.skipped += 1;
            continue;
        }
        let title = obj
            .get("configTitle")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        let raw_rom_dir = obj
            .get("romDirectory")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let rom_directory = expand_tilde(raw_rom_dir, &env);
        let glob = obj
            .get("parserInputs")
            .and_then(Value::as_object)
            .and_then(|inputs| inputs.get("glob"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        let raw_exe = match obj.get("executable") {
            Some(Value::String(s)) => s.trim(),
            Some(Value::Object(m)) => m.get("path").and_then(Value::as_str).unwrap_or("").trim(),
            _ => "",
        };
        if rom_directory.is_empty() || glob.is_empty() || raw_exe.is_empty() {
            scan.skipped += 1;
            continue;
        }
        if let Err(err) = RomGlob::parse(&glob) {
            let label = if title.is_empty() {
                rom_directory.as_str()
            } else {
                title.as_str()
            };
            scan.errors.push(format!("{label}: {err}"));
            continue;
        }
        let raw_args = obj
            .get("executableArgs")
            .and_then(Value::as_str)
            .unwrap_or("");
        let expanded_exe = expand_tilde(raw_exe, &env);
        let (launch_kind, executable, flatpak_id, args_template, unresolved) =
            parse_launch(&expanded_exe, raw_args);
        if !unresolved.is_empty() {
            let label = if title.is_empty() {
                rom_directory.as_str()
            } else {
                title.as_str()
            };
            scan.errors.push(format!(
                "{label}: unsupported Steam ROM Manager variable(s) {}",
                unresolved.join(", ")
            ));
            continue;
        }

        let def_id = flatpak_id
            .as_deref()
            .map(guess_definition_id)
            .filter(|id| *id != "custom")
            .or_else(|| {
                let base = Path::new(&expanded_exe)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");
                let guessed = guess_definition_id(base);
                (guessed != "custom").then_some(guessed)
            })
            .or_else(|| {
                let guessed = guess_definition_id(&title);
                (guessed != "custom").then_some(guessed)
            })
            .unwrap_or("custom");

        let emulator_name = definition(def_id)
            .filter(|d| d.id != "custom")
            .map(|d| d.name.to_owned())
            .or_else(|| (!title.is_empty()).then(|| title.clone()))
            .unwrap_or_else(|| {
                Path::new(&expanded_exe)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Custom".into())
            });

        let category = obj.get("steamCategory").and_then(clean_category);
        let (profile_id, platform_name, extensions) =
            guess_profile(def_id, category.as_deref(), &rom_directory, &title);
        let display_title = if title.is_empty() {
            format!("{emulator_name} · {platform_name}")
        } else {
            title
        };

        scan.parsers.push(SrmParser {
            title: display_title,
            definition_id: def_id.into(),
            profile_id,
            emulator_name,
            platform_name,
            executable,
            launch_kind,
            flatpak_id,
            args_template,
            rom_directory,
            rom_glob: glob,
            extensions,
        });
    }

    Ok(scan)
}

fn expand_tilde(raw: &str, env: &dyn DetectEnv) -> String {
    let trimmed = raw.trim();
    let Some(home) = env.home() else {
        return trimmed.to_owned();
    };
    if trimmed == "~" {
        return home.to_string_lossy().into_owned();
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        return home.join(rest).to_string_lossy().into_owned();
    }
    trimmed.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_srm_parsers_for_eden_and_flatpak_dolphin() {
        let json = r#"[
            {
                "parserType": "Glob",
                "configTitle": "Nintendo Switch - Eden",
                "steamCategory": "${Nintendo Switch}",
                "romDirectory": "/roms/switch",
                "executable": { "path": "/opt/Eden-Linux.AppImage" },
                "executableArgs": "-f -g \"${filePath}\"",
                "parserInputs": { "glob": "${title}/@(*[BASE]*.nsp|*.xci)" },
                "disabled": false
            },
            {
                "parserType": "Glob",
                "configTitle": "Nintendo GameCube - Dolphin",
                "steamCategory": "${Nintendo GameCube}",
                "romDirectory": "/roms/gamecube",
                "executable": { "path": "/usr/bin/flatpak" },
                "executableArgs": "run org.DolphinEmu.dolphin-emu --exec=\"${filePath}\" --batch",
                "parserInputs": { "glob": "${title}.@(rvz|iso)" },
                "disabled": false
            },
            {
                "parserType": "Glob",
                "configTitle": "Disabled",
                "romDirectory": "/roms/disabled",
                "executable": { "path": "/bin/emu" },
                "parserInputs": { "glob": "*.rom" },
                "disabled": true
            }
        ]"#;

        let scan = parse_config_json("userConfigurations.json", json).unwrap();
        assert_eq!(scan.skipped, 1);
        assert!(scan.errors.is_empty());
        assert_eq!(scan.parsers.len(), 2);

        let eden = &scan.parsers[0];
        assert_eq!(eden.definition_id, "eden");
        assert_eq!(eden.emulator_name, "Eden");
        assert_eq!(eden.platform_name, "Nintendo Switch");
        assert_eq!(eden.args_template, "-f -g \"{ImagePath}\"");

        let dolphin = &scan.parsers[1];
        assert_eq!(dolphin.definition_id, "dolphin");
        assert_eq!(dolphin.profile_id, "gamecube");
        if !cfg!(windows) {
            assert_eq!(dolphin.launch_kind, LaunchKind::Flatpak);
            assert_eq!(
                dolphin.flatpak_id.as_deref(),
                Some("org.DolphinEmu.dolphin-emu")
            );
            assert_eq!(dolphin.args_template, "--exec=\"{ImagePath}\" --batch");
        }
    }
}
