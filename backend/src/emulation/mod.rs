pub mod catalog;
pub mod detect;
pub mod glob;
pub mod install;
pub mod scan;
pub mod setup;
pub mod srm;
pub mod steam_sync;

pub use catalog::{
    EmulatorDefinition, EmulatorProfile, LaunchKind, definition, definitions, definition_profile,
    expand_argv, guess_definition_id,
};
pub use detect::{
    DetectEnv, DetectedEmulator, SystemEnv, detect_emulators, detect_emulators_with_data,
};
pub use install::{
    EmulatorInstallSpec, InstallSource, install_emulator, install_spec, install_specs, installable,
    managed_executable, uninstall_emulator,
};
pub use scan::{ScannedRom, clean_rom_title, scan_directory};
pub use setup::{
    EmulatorSetupStatus, ImportGamesReport, SdlController, SwitchKeysReport,
    auto_configure_emulator, auto_discovered_rom_folders, configure_emulator, import_games,
    inspect_setup, install_switch_firmware, install_switch_keys, is_steam_deck, sdl_joystick_guid,
    sync_controller_for_launch,
};
pub use srm::{SrmParser, SrmScan, default_config_paths, find_config_file, load_config, parse_config_json};
pub use steam_sync::{SteamShortcut, SteamSyncReport, compute_shortcut_appid, sync_emulated_to_steam};
