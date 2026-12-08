const BY_NAME: &[(&str, &[u32])] = &[
    ("nes", &[7, 81]),
    ("nintendoentertainmentsystem", &[7, 81]),
    ("famicom", &[7, 81]),
    ("famicomdisksystem", &[81]),
    ("snes", &[3]),
    ("supernintendo", &[3]),
    ("supernintendoentertainmentsystem", &[3]),
    ("superfamicom", &[3]),
    ("gameboy", &[4, 6]),
    ("gb", &[4, 6]),
    ("gameboycolor", &[6, 4]),
    ("gbc", &[6, 4]),
    ("gameboyadvance", &[5]),
    ("gba", &[5]),
    ("nintendo64", &[2]),
    ("n64", &[2]),
    ("nintendods", &[18, 78]),
    ("nds", &[18, 78]),
    ("nintendodsi", &[78, 18]),
    ("nintendo3ds", &[62]),
    ("3ds", &[62]),
    ("gamecube", &[16]),
    ("nintendogamecube", &[16]),
    ("ngc", &[16]),
    ("dolphin", &[16, 19]),
    ("wii", &[19]),
    ("nintendowii", &[19]),
    ("wiiu", &[20]),
    ("megadrive", &[1, 10, 9]),
    ("genesis", &[1, 10, 9]),
    ("segagenesis", &[1, 10, 9]),
    ("segamegadrive", &[1, 10, 9]),
    ("sega32x", &[10]),
    ("segacd", &[9]),
    ("mastersystem", &[11]),
    ("segamastersystem", &[11]),
    ("gamegear", &[15]),
    ("saturn", &[39]),
    ("segasaturn", &[39]),
    ("dreamcast", &[40]),
    ("segadreamcast", &[40]),
    ("flycast", &[40]),
    ("playstation", &[12]),
    ("ps1", &[12]),
    ("psx", &[12]),
    ("duckstation", &[12]),
    ("playstation2", &[21]),
    ("ps2", &[21]),
    ("pcsx2", &[21]),
    ("psp", &[41]),
    ("playstationportable", &[41]),
    ("ppsspp", &[41]),
    ("pcengine", &[8, 76]),
    ("turbografx16", &[8, 76]),
    ("neogeopocket", &[14]),
    ("wonderswan", &[53]),
    ("atarilynx", &[13]),
    ("atari2600", &[25]),
    ("arcade", &[27]),
    ("msdos", &[26]),
];

const NAMES: &[(u32, &str)] = &[
    (1, "Mega Drive"),
    (2, "Nintendo 64"),
    (3, "SNES"),
    (4, "Game Boy"),
    (5, "Game Boy Advance"),
    (6, "Game Boy Color"),
    (7, "NES"),
    (8, "PC Engine"),
    (9, "Sega CD"),
    (10, "32X"),
    (11, "Master System"),
    (12, "PlayStation"),
    (13, "Atari Lynx"),
    (14, "Neo Geo Pocket"),
    (15, "Game Gear"),
    (16, "GameCube"),
    (17, "Atari Jaguar"),
    (18, "Nintendo DS"),
    (19, "Wii"),
    (20, "Wii U"),
    (21, "PlayStation 2"),
    (22, "Xbox"),
    (25, "Atari 2600"),
    (26, "MS-DOS"),
    (27, "Arcade"),
    (39, "Saturn"),
    (40, "Dreamcast"),
    (41, "PlayStation Portable"),
    (53, "WonderSwan"),
    (62, "Nintendo 3DS"),
    (76, "PC Engine CD"),
    (78, "Nintendo DSi"),
    (81, "Famicom Disk System"),
];

pub fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn for_name(name: &str) -> &'static [u32] {
    let key = normalize(name);
    BY_NAME
        .iter()
        .find(|(k, _)| *k == key)
        .map_or(&[], |(_, ids)| ids)
}

pub fn console_name(id: u32) -> String {
    NAMES
        .iter()
        .find(|(k, _)| *k == id)
        .map_or_else(|| format!("Console {id}"), |(_, n)| (*n).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_emulator_and_console_names() {
        assert_eq!(for_name("PlayStation 2"), [21]);
        assert_eq!(for_name("PCSX2"), [21]);
        assert_eq!(for_name("Dolphin"), [16, 19]);
        assert_eq!(for_name("Super Nintendo"), [3]);
        assert_eq!(console_name(21), "PlayStation 2");
        assert_eq!(console_name(999), "Console 999");
    }
}
