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
const PS2_EXTS: &[&str] = &["iso", "chd", "cso", "zso", "bin", "gz", "mdf", "nrg", "m3u"];
const PS1_EXTS: &[&str] = &["chd", "cue", "bin", "pbp", "iso", "m3u", "ecm", "mds", "img"];
const PSP_EXTS: &[&str] = &["iso", "cso", "chd", "pbp", "elf", "prx"];
const PS3_EXTS: &[&str] = &["bin", "iso", "ps3", "pkg", "desktop"];
const PS4_EXTS: &[&str] = &["bin", "pkg", "elf"];
const XBOX360_EXTS: &[&str] = &["iso", "xex", "zar", "god"];
const SNES_EXTS: &[&str] = &["sfc", "smc", "fig", "swc", "zip", "7z"];
const NES_EXTS: &[&str] = &["nes", "unf", "unif", "fds", "zip", "7z"];
const N64_EXTS: &[&str] = &["z64", "n64", "v64", "ndd", "zip", "7z"];
const GENESIS_EXTS: &[&str] = &["md", "gen", "smd", "bin", "zip", "7z"];

static DEFINITIONS: &[EmulatorDefinition] = &[
    EmulatorDefinition {
        id: "eden",
        name: "Eden",
        linux_binaries: &["eden", "Eden", "eden-qt", "eden-cli"],
        appimage_prefixes: &["eden"],
        windows_binaries: &["eden.exe", "eden-cli.exe"],
        windows_folders: &["Eden"],
        flatpak_ids: &["dev.eden_emu.eden", "org.eden_emu.eden"],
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
            arguments: "-f -g {ImagePath}",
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
        id: "pcsx2",
        name: "PCSX2",
        linux_binaries: &["pcsx2-qt", "pcsx2"],
        appimage_prefixes: &["pcsx2"],
        windows_binaries: &["pcsx2-qt.exe", "pcsx2.exe"],
        windows_folders: &["PCSX2"],
        flatpak_ids: &["net.pcsx2.PCSX2"],
        flatpak_extra_args: &[],
        profiles: &[EmulatorProfile {
            id: "ps2",
            name: "PlayStation 2",
            platform_id: "sony_ps2",
            platform_name: "PlayStation 2",
            launchbox_platform: "Sony Playstation 2",
            extensions: PS2_EXTS,
            playlists: &["m3u"],
            arguments: "-batch -fullscreen {ImagePath}",
        }],
    },
    EmulatorDefinition {
        id: "duckstation",
        name: "DuckStation",
        linux_binaries: &["duckstation-qt", "duckstation"],
        appimage_prefixes: &["duckstation"],
        windows_binaries: &["duckstation-qt-x64-ReleaseLTCG.exe", "duckstation.exe"],
        windows_folders: &["DuckStation"],
        flatpak_ids: &["org.duckstation.DuckStation"],
        flatpak_extra_args: &[],
        profiles: &[EmulatorProfile {
            id: "ps1",
            name: "PlayStation",
            platform_id: "sony_ps1",
            platform_name: "PlayStation",
            launchbox_platform: "Sony Playstation",
            extensions: PS1_EXTS,
            playlists: &["m3u"],
            arguments: "-batch -fullscreen {ImagePath}",
        }],
    },
    EmulatorDefinition {
        id: "ppsspp",
        name: "PPSSPP",
        linux_binaries: &["PPSSPPQt", "PPSSPPSDL", "ppsspp"],
        appimage_prefixes: &["ppsspp"],
        windows_binaries: &["PPSSPPWindows64.exe", "PPSSPPWindows.exe"],
        windows_folders: &["PPSSPP"],
        flatpak_ids: &["org.ppsspp.PPSSPP"],
        flatpak_extra_args: &[],
        profiles: &[EmulatorProfile {
            id: "psp",
            name: "PlayStation Portable",
            platform_id: "sony_psp",
            platform_name: "PlayStation Portable",
            launchbox_platform: "Sony PSP",
            extensions: PSP_EXTS,
            playlists: &[],
            arguments: "--fullscreen {ImagePath}",
        }],
    },
    EmulatorDefinition {
        id: "rpcs3",
        name: "RPCS3",
        linux_binaries: &["rpcs3"],
        appimage_prefixes: &["rpcs3"],
        windows_binaries: &["rpcs3.exe"],
        windows_folders: &["RPCS3", "rpcs3"],
        flatpak_ids: &["net.rpcs3.RPCS3"],
        flatpak_extra_args: &[],
        profiles: &[EmulatorProfile {
            id: "ps3",
            name: "PlayStation 3",
            platform_id: "sony_ps3",
            platform_name: "PlayStation 3",
            launchbox_platform: "Sony Playstation 3",
            extensions: PS3_EXTS,
            playlists: &[],
            arguments: "--no-gui {ImagePath}",
        }],
    },
    EmulatorDefinition {
        id: "shadps4",
        name: "shadPS4",
        linux_binaries: &["shadps4", "shadPS4"],
        appimage_prefixes: &["shadps4"],
        windows_binaries: &["shadPS4.exe", "shadps4.exe"],
        windows_folders: &["shadPS4", "shadps4"],
        flatpak_ids: &["net.shadps4.shadPS4"],
        flatpak_extra_args: &[],
        profiles: &[EmulatorProfile {
            id: "ps4",
            name: "PlayStation 4",
            platform_id: "sony_ps4",
            platform_name: "PlayStation 4",
            launchbox_platform: "Sony Playstation 4",
            extensions: PS4_EXTS,
            playlists: &[],
            arguments: "-g {ImagePath}",
        }],
    },
    EmulatorDefinition {
        id: "xenia",
        name: "Xenia",
        linux_binaries: &["xenia_canary", "xenia"],
        appimage_prefixes: &["xenia"],
        windows_binaries: &["xenia_canary.exe", "xenia.exe"],
        windows_folders: &["Xenia", "xenia_canary", "xenia"],
        flatpak_ids: &[],
        flatpak_extra_args: &[],
        profiles: &[EmulatorProfile {
            id: "xbox360",
            name: "Xbox 360",
            platform_id: "microsoft_xbox360",
            platform_name: "Xbox 360",
            launchbox_platform: "Microsoft Xbox 360",
            extensions: XBOX360_EXTS,
            playlists: &[],
            arguments: "{ImagePath}",
        }],
    },
    EmulatorDefinition {
        id: "retroarch",
        name: "RetroArch",
        linux_binaries: &["retroarch"],
        appimage_prefixes: &["retroarch"],
        windows_binaries: &["retroarch.exe"],
        windows_folders: &["RetroArch", "RetroArch-Win64"],
        flatpak_ids: &["org.libretro.RetroArch"],
        flatpak_extra_args: &[],
        profiles: &[
            EmulatorProfile {
                id: "snes",
                name: "Super Nintendo",
                platform_id: "nintendo_snes",
                platform_name: "Super Nintendo",
                launchbox_platform: "Super Nintendo Entertainment System",
                extensions: SNES_EXTS,
                playlists: &[],
                arguments: "-f {ImagePath}",
            },
            EmulatorProfile {
                id: "nes",
                name: "Nintendo (NES)",
                platform_id: "nintendo_nes",
                platform_name: "NES",
                launchbox_platform: "Nintendo Entertainment System",
                extensions: NES_EXTS,
                playlists: &[],
                arguments: "-f {ImagePath}",
            },
            EmulatorProfile {
                id: "n64",
                name: "Nintendo 64",
                platform_id: "nintendo_n64",
                platform_name: "Nintendo 64",
                launchbox_platform: "Nintendo 64",
                extensions: N64_EXTS,
                playlists: &[],
                arguments: "-f {ImagePath}",
            },
            EmulatorProfile {
                id: "genesis",
                name: "Sega Genesis / Mega Drive",
                platform_id: "sega_genesis",
                platform_name: "Sega Genesis",
                launchbox_platform: "Sega Genesis",
                extensions: GENESIS_EXTS,
                playlists: &[],
                arguments: "-f {ImagePath}",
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
        ("pcsx2", "pcsx2"),
        ("duckstation", "duckstation"),
        ("ppsspp", "ppsspp"),
        ("rpcs3", "rpcs3"),
        ("shadps4", "shadps4"),
        ("xenia", "xenia"),
        ("retroarch", "retroarch"),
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
                "eden",
                "ryubing",
                "kenji_nx",
                "cemu",
                "azahar",
                "dolphin",
                "melonds",
                "mgba",
                "pcsx2",
                "duckstation",
                "ppsspp",
                "rpcs3",
                "shadps4",
                "xenia",
                "retroarch",
                "custom",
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
            ["-f", "-g", "/roms/wiiu/BotW.wua"]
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
