use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchKind {
    #[default]
    Native,
    Flatpak,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmulatorProfile {
    pub id: &'static str,
    pub name: &'static str,
    pub platform_id: &'static str,
    pub platform_name: &'static str,
    pub launchbox_platform: &'static str,
    pub extensions: &'static [&'static str],
    pub playlists: &'static [&'static str],
    pub arguments: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmulatorDefinition {
    pub id: &'static str,
    pub name: &'static str,
    pub linux_binaries: &'static [&'static str],
    pub appimage_prefixes: &'static [&'static str],
    pub windows_binaries: &'static [&'static str],
    pub windows_folders: &'static [&'static str],
    pub flatpak_ids: &'static [&'static str],
    pub flatpak_extra_args: &'static [&'static str],
    pub profiles: &'static [EmulatorProfile],
}

const SWITCH_EXTS: &[&str] = &["nsp", "xci", "nca", "nro", "nso"];
const WIIU_EXTS: &[&str] = &["wua", "wud", "wux", "rpx", "iso", "wad", "elf"];
const N3DS_EXTS: &[&str] = &["3ds", "3dsx", "cci", "cxi", "app", "cia", "zcci", "z3dsx", "zip", "7z"];
const GC_EXTS: &[&str] = &["rvz", "iso", "gcz", "gcm", "ciso", "wia", "dol", "elf", "tgc", "wad", "m3u"];
const WII_EXTS: &[&str] = &["rvz", "wbfs", "iso", "gcz", "ciso", "wia", "dol", "elf", "tgc", "wad", "m3u"];
const NDS_EXTS: &[&str] = &["nds", "dsi", "ids", "srl", "zip", "7z"];
const GBA_EXTS: &[&str] = &["gba", "agb", "mb", "zip", "7z"];
const GB_EXTS: &[&str] = &["gb", "gbc", "sgb", "zip", "7z"];

static DEFINITIONS: &[EmulatorDefinition] = &[
    EmulatorDefinition {
        id: "eden",
        name: "Eden",
        linux_binaries: &["eden", "eden-cli"],
        appimage_prefixes: &["eden"],
        windows_binaries: &["eden.exe", "eden-cli.exe"],
        windows_folders: &["Eden"],
        flatpak_ids: &["org.eden_emu.eden"],
        flatpak_extra_args: &[],
        profiles: &[EmulatorProfile {
            id: "switch",
            name: "Nintendo Switch",
            platform_id: "nintendo_switch",
            platform_name: "Nintendo Switch",
            launchbox_platform: "Nintendo Switch",
            extensions: SWITCH_EXTS,
            playlists: &[],
            arguments: "-f -g {ImagePath}",
        }],
    },
    EmulatorDefinition {
        id: "ryubing",
        name: "Ryubing",
        linux_binaries: &["ryubing", "Ryubing", "ryujinx", "Ryujinx"],
        appimage_prefixes: &["ryubing", "ryujinx"],
        windows_binaries: &["Ryubing.exe", "Ryujinx.exe"],
        windows_folders: &["Ryubing", "Ryujinx"],
        flatpak_ids: &[
            "io.github.ryubing.Ryubing",
            "io.github.ryubing.Ryujinx",
            "org.ryujinx.Ryujinx",
        ],
        flatpak_extra_args: &[],
        profiles: &[EmulatorProfile {
            id: "switch",
            name: "Nintendo Switch",
            platform_id: "nintendo_switch",
            platform_name: "Nintendo Switch",
            launchbox_platform: "Nintendo Switch",
            extensions: SWITCH_EXTS,
            playlists: &[],
            arguments: "{ImagePath}",
        }],
    },
    EmulatorDefinition {
        id: "kenji_nx",
        name: "Kenji-NX",
        linux_binaries: &["kenjinx", "Kenji-NX", "kenji-nx", "KenjiNX"],
        appimage_prefixes: &["kenji-nx", "kenjinx"],
        windows_binaries: &["Kenji-NX.exe", "KenjiNX.exe", "kenjinx.exe"],
        windows_folders: &["Kenji-NX", "KenjiNX", "kenjinx"],
        flatpak_ids: &["org.kenjinx.KenjiNX", "io.github.kenjinx.KenjiNX"],
        flatpak_extra_args: &[],
        profiles: &[EmulatorProfile {
            id: "switch",
            name: "Nintendo Switch",
            platform_id: "nintendo_switch",
            platform_name: "Nintendo Switch",
            launchbox_platform: "Nintendo Switch",
            extensions: SWITCH_EXTS,
            playlists: &[],
            arguments: "{ImagePath}",
        }],
    },
    EmulatorDefinition {
        id: "cemu",
        name: "Cemu",
        linux_binaries: &["cemu", "Cemu"],
        appimage_prefixes: &["cemu"],
        windows_binaries: &["Cemu.exe"],
        windows_folders: &["Cemu"],
        flatpak_ids: &["info.cemu.Cemu"],
        flatpak_extra_args: &[],
        profiles: &[EmulatorProfile {
            id: "wiiu",
            name: "Nintendo Wii U",
            platform_id: "nintendo_wiiu",
            platform_name: "Nintendo Wii U",
            launchbox_platform: "Nintendo Wii U",
            extensions: WIIU_EXTS,
            playlists: &[],
            arguments: "-g {ImagePath} -f",
        }],
    },
    EmulatorDefinition {
        id: "azahar",
        name: "Azahar",
        linux_binaries: &["azahar", "Azahar", "azahar-qt"],
        appimage_prefixes: &["azahar"],
        windows_binaries: &["azahar.exe"],
        windows_folders: &["Azahar"],
        flatpak_ids: &["org.azahar_emu.Azahar"],
        flatpak_extra_args: &[],
        profiles: &[EmulatorProfile {
            id: "3ds",
            name: "Nintendo 3DS",
            platform_id: "nintendo_3ds",
            platform_name: "Nintendo 3DS",
            launchbox_platform: "Nintendo 3DS",
            extensions: N3DS_EXTS,
            playlists: &[],
            arguments: "{ImagePath}",
        }],
    },
    EmulatorDefinition {
        id: "dolphin",
        name: "Dolphin",
        linux_binaries: &["dolphin-emu"],
        appimage_prefixes: &["dolphin-emu", "dolphin_emu"],
        windows_binaries: &["Dolphin.exe"],
        windows_folders: &["Dolphin", "Dolphin-x64", "Dolphin Emulator"],
        flatpak_ids: &["org.DolphinEmu.dolphin-emu"],
        flatpak_extra_args: &[],
        profiles: &[
            EmulatorProfile {
                id: "gamecube",
                name: "GameCube",
                platform_id: "nintendo_gamecube",
                platform_name: "Nintendo GameCube",
                launchbox_platform: "Nintendo GameCube",
                extensions: GC_EXTS,
                playlists: &["m3u"],
                arguments: "--exec={ImagePath} --batch",
            },
            EmulatorProfile {
                id: "wii",
                name: "Wii",
                platform_id: "nintendo_wii",
                platform_name: "Nintendo Wii",
                launchbox_platform: "Nintendo Wii",
                extensions: WII_EXTS,
                playlists: &["m3u"],
                arguments: "--exec={ImagePath} --batch",
            },
        ],
    },
    EmulatorDefinition {
        id: "melonds",
        name: "melonDS",
        linux_binaries: &["melonDS", "melonds"],
        appimage_prefixes: &["melonds"],
        windows_binaries: &["melonDS.exe"],
        windows_folders: &["melonDS"],
        flatpak_ids: &["net.kuribo64.melonDS"],
        flatpak_extra_args: &[],
        profiles: &[EmulatorProfile {
            id: "nds",
            name: "Nintendo DS",
            platform_id: "nintendo_ds",
            platform_name: "Nintendo DS",
            launchbox_platform: "Nintendo DS",
            extensions: NDS_EXTS,
            playlists: &[],
            arguments: "{ImagePath}",
        }],
    },
    EmulatorDefinition {
        id: "mgba",
        name: "mGBA",
        linux_binaries: &["mgba-qt", "mgba"],
        appimage_prefixes: &["mgba"],
        windows_binaries: &["mGBA.exe"],
        windows_folders: &["mGBA"],
        flatpak_ids: &["io.mgba.mGBA"],
        flatpak_extra_args: &[],
        profiles: &[
            EmulatorProfile {
                id: "gba",
                name: "Game Boy Advance",
                platform_id: "nintendo_gameboyadvance",
                platform_name: "Game Boy Advance",
                launchbox_platform: "Nintendo Game Boy Advance",
                extensions: GBA_EXTS,
                playlists: &[],
                arguments: "{ImagePath}",
            },
            EmulatorProfile {
                id: "gb",
                name: "Game Boy / Color",
                platform_id: "nintendo_gameboy",
                platform_name: "Game Boy",
                launchbox_platform: "Nintendo Game Boy",
                extensions: GB_EXTS,
                playlists: &[],
                arguments: "{ImagePath}",
            },
        ],
    },
    EmulatorDefinition {
        id: "custom",
        name: "Custom emulator",
        linux_binaries: &[],
        appimage_prefixes: &[],
        windows_binaries: &[],
        windows_folders: &[],
        flatpak_ids: &[],
        flatpak_extra_args: &[],
        profiles: &[EmulatorProfile {
            id: "custom",
            name: "Custom",
            platform_id: "custom",
            platform_name: "Emulated",
            launchbox_platform: "",
            extensions: &[],
            playlists: &["m3u"],
            arguments: "{ImagePath}",
        }],
    },
];

pub fn definitions() -> &'static [EmulatorDefinition] {
    DEFINITIONS
}

pub fn definition(id: &str) -> Option<&'static EmulatorDefinition> {
    DEFINITIONS.iter().find(|def| def.id == id)
}

pub fn definition_profile(def_id: &str, profile_id: &str) -> Option<&'static EmulatorProfile> {
    let def = definition(def_id)?;
    def.profiles
        .iter()
        .find(|p| p.id == profile_id)
        .or_else(|| def.profiles.first())
}

pub fn guess_definition_id(name: &str) -> &'static str {
    let normalized: String = name
        .to_ascii_lowercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    if normalized.is_empty() {
        return "custom";
    }
    const ALIASES: &[(&str, &str)] = &[
        ("eden", "eden"),
        ("kenjinx", "kenji_nx"),
        ("ryubing", "ryubing"),
        ("ryujinx", "ryubing"),
        ("cemu", "cemu"),
        ("azahar", "azahar"),
        ("citra", "azahar"),
        ("dolphin", "dolphin"),
        ("melonds", "melonds"),
        ("mgba", "mgba"),
    ];
    for &(needle, id) in ALIASES {
        if normalized.contains(needle) {
            return id;
        }
    }
    "custom"
}

pub fn split_command_args(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if cfg!(windows) {
        split_windows_args(trimmed)
    } else {
        shlex::split(trimmed)
            .unwrap_or_else(|| trimmed.split_whitespace().map(str::to_owned).collect())
    }
}

fn split_windows_args(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut has_token = false;
    for ch in input.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some(_) => {
                current.push(ch);
            }
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                has_token = true;
            }
            None if ch.is_whitespace() => {
                if has_token {
                    out.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            None => {
                current.push(ch);
                has_token = true;
            }
        }
    }
    if has_token {
        out.push(current);
    }
    out
}

pub fn expand_argv(
    template: &str,
    rom_path: &str,
    emulator_executable: &str,
    title: &str,
) -> Vec<String> {
    let rom = Path::new(rom_path);
    let image_name = rom
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let image_name_no_ext = rom
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let image_dir = rom
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let emulator_dir = Path::new(emulator_executable)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();

    let effective = if template.trim().is_empty() {
        "{ImagePath}"
    } else {
        template.trim()
    };
    let had_image_var = effective.contains("{ImagePath}")
        || effective.contains("{ImageName}")
        || effective.contains("{ImageNameNoExt}")
        || effective.contains("{ImageDir}");

    let pairs = [
        ("{ImagePath}", rom_path),
        ("{ImageName}", image_name.as_str()),
        ("{ImageNameNoExt}", image_name_no_ext.as_str()),
        ("{ImageDir}", image_dir.as_str()),
        ("{EmulatorDir}", emulator_dir.as_str()),
        ("{Name}", title),
    ];

    let mut args: Vec<String> = split_command_args(effective)
        .into_iter()
        .map(|part| {
            let mut value = part;
            for (placeholder, replacement) in pairs {
                if !replacement.is_empty() {
                    value = value.replace(placeholder, replacement);
                }
            }
            value
        })
        .filter(|part| !part.is_empty())
        .collect();

    if !had_image_var && !rom_path.is_empty() && !args.iter().any(|arg| arg == rom_path) {
        args.push(rom_path.to_owned());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_modern_nintendo_emulators_are_present_and_expand_templates() {
        let ids: Vec<_> = definitions().iter().map(|d| d.id).collect();
        assert_eq!(
            ids,
            [
                "eden", "ryubing", "kenji_nx", "cemu", "azahar", "dolphin", "melonds", "mgba",
                "custom"
            ]
        );
        let rom = "/roms/switch/Zelda Tears of the Kingdom.nsp";
        assert_eq!(
            expand_argv(
                definition_profile("eden", "switch").unwrap().arguments,
                rom,
                "/opt/eden",
                "Zelda"
            ),
            ["-f", "-g", rom]
        );
        assert_eq!(
            expand_argv(
                definition_profile("cemu", "wiiu").unwrap().arguments,
                "/roms/wiiu/BotW.wua",
                "/usr/bin/cemu",
                "BotW"
            ),
            ["-g", "/roms/wiiu/BotW.wua", "-f"]
        );
        assert_eq!(
            expand_argv(
                definition_profile("dolphin", "gamecube").unwrap().arguments,
                "/roms/gc/Melee.rvz",
                "/usr/bin/dolphin-emu",
                "Melee"
            ),
            ["--exec=/roms/gc/Melee.rvz", "--batch"]
        );
        assert_eq!(
            expand_argv("--fullscreen", rom, "/opt/future-fork", "Zelda"),
            ["--fullscreen", rom]
        );
    }

    #[test]
    fn guesses_modern_fork_names_correctly() {
        assert_eq!(guess_definition_id("Eden-Linux-v0.0.4.AppImage"), "eden");
        assert_eq!(guess_definition_id("io.github.ryubing.Ryubing"), "ryubing");
        assert_eq!(guess_definition_id("Kenji-NX"), "kenji_nx");
        assert_eq!(guess_definition_id("org.azahar_emu.Azahar"), "azahar");
        assert_eq!(guess_definition_id("info.cemu.Cemu"), "cemu");
        assert_eq!(guess_definition_id("dolphin-emu"), "dolphin");
        assert_eq!(guess_definition_id("melonDS"), "melonds");
        assert_eq!(guess_definition_id("mGBA"), "mgba");
        assert_eq!(guess_definition_id("FutureFork"), "custom");
    }
}
