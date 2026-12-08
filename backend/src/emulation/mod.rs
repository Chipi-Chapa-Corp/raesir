pub mod catalog;
pub mod detect;
pub mod glob;
pub mod scan;
pub mod srm;

pub use catalog::{
    EmulatorDefinition, EmulatorProfile, LaunchKind, definition, definitions, definition_profile,
    expand_argv, guess_definition_id,
};
pub use detect::{DetectEnv, DetectedEmulator, SystemEnv, detect_emulators};
pub use scan::{ScannedRom, clean_rom_title, scan_directory};
pub use srm::{SrmParser, SrmScan, default_config_paths, find_config_file, load_config, parse_config_json};
