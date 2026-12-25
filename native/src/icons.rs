use gpui::{prelude::*, *};
use std::borrow::Cow;

pub fn assets() -> AssetRegistry {
    macro_rules! asset {
        ($name:literal, $file:literal) => {
            (
                $name,
                Cow::Borrowed(include_bytes!(concat!("../../static/icons/", $file)).as_slice()),
            )
        };
    }
    [
        (
            "source-raesir",
            Cow::Borrowed(include_bytes!("../../build/icon.png").as_slice()),
        ),
        asset!("source-gamebanana", "mod-sources/gamebanana.png"),
        asset!("source-hexium", "mod-sources/hexium.png"),
        asset!("source-nexus", "mod-sources/nexus.png"),
        asset!("source-thunderstore", "mod-sources/thunderstore.png"),
        asset!("source-modworkshop", "mod-sources/modworkshop.png"),
        asset!("eye", "lucide/eye.svg"),
        asset!("tux", "tux.png"),
        asset!("macos", "macos.svg"),
        asset!("spinner", "lucide/loader-circle.svg"),
        asset!("mods", "lucide/puzzle.svg"),
        asset!("joystick", "lucide/joystick.svg"),
        asset!("edit", "lucide/pencil.svg"),
        asset!("trending", "lucide/trending-up.svg"),
        asset!("users", "lucide/users.svg"),
        asset!("message-circle", "lucide/message-circle.svg"),
        asset!("send", "lucide/send.svg"),
        asset!("filters", "lucide/funnel.svg"),
        asset!("view-list", "lucide/list.svg"),
        asset!("dices", "lucide/dices.svg"),
        asset!("trophy", "lucide/trophy.svg"),
        asset!("home", "lucide/home.svg"),
        asset!("wifi", "lucide/wifi.svg"),
        asset!("wifi-off", "lucide/wifi-off.svg"),
        asset!("plane", "lucide/plane.svg"),
        asset!("ethernet-port", "lucide/ethernet-port.svg"),
        asset!("battery-full", "lucide/battery-full.svg"),
        asset!("battery-medium", "lucide/battery-medium.svg"),
        asset!("battery-low", "lucide/battery-low.svg"),
        asset!("battery-charging", "lucide/battery-charging.svg"),
        asset!("bluetooth", "lucide/bluetooth.svg"),
        asset!("arrow-big-up", "lucide/arrow-big-up.svg"),
        asset!("corner-down-left", "lucide/corner-down-left.svg"),
        asset!("delete", "lucide/delete.svg"),
        asset!("space", "lucide/space.svg"),
        asset!("menu-lines", "lucide/menu-lines.svg"),
        asset!("sun", "lucide/sun.svg"),
        asset!("moon", "lucide/moon.svg"),
        asset!("power", "lucide/power.svg"),
        asset!("monitor", "lucide/monitor.svg"),
        asset!("camera", "lucide/camera.svg"),
        asset!("gauge", "lucide/gauge.svg"),
        asset!("rotate-cw", "lucide/rotate-cw.svg"),
        asset!("zap", "lucide/zap.svg"),
        asset!("check", "adwaita/object-select-symbolic.svg"),
        asset!("verified-symbolic", "verified-symbolic.svg"),
        asset!("face-sad-symbolic", "adwaita/face-sad-symbolic.svg"),
        asset!("emote-sick", "adwaita/emote-sick.svg"),
        asset!(
            "face-smile-big-symbolic",
            "adwaita/face-smile-big-symbolic.svg"
        ),
        asset!("calendar", "adwaita/x-office-calendar-symbolic.svg"),
        asset!("esrb-e", "ratings/esrb-e.svg"),
        asset!("esrb-e10", "ratings/esrb-e10.svg"),
        asset!("esrb-t", "ratings/esrb-t.svg"),
        asset!("esrb-m", "ratings/esrb-m.svg"),
        asset!("esrb-ao", "ratings/esrb-ao.svg"),
        asset!("esrb-rp", "ratings/esrb-rp.svg"),
        asset!("pegi-3", "ratings/pegi-3.jpg"),
        asset!("pegi-7", "ratings/pegi-7.jpg"),
        asset!("pegi-12", "ratings/pegi-12.jpg"),
        asset!("pegi-16", "ratings/pegi-16.jpg"),
        asset!("pegi-18", "ratings/pegi-18.jpg"),
        asset!("star", "adwaita/starred-symbolic.svg"),
        asset!("star-empty", "adwaita/non-starred-symbolic.svg"),
        asset!("age", "adwaita/security-high-symbolic.svg"),
        asset!("cloud", "adwaita/cloud-deploy-symbolic.svg"),
        asset!("warning", "adwaita/dialog-warning-symbolic.svg"),
        asset!("expand", "adwaita/go-down-symbolic.svg"),
        asset!("collapse", "adwaita/go-up-symbolic.svg"),
        asset!("more", "adwaita/list-add-symbolic.svg"),
        asset!("achievement-more", "adwaita/dots-horizontal-symbolic.svg"),
        asset!("rare", "material/flash_on.svg"),
        asset!("thumb-up", "material/thumb_up.svg"),
        asset!("thumb-down", "material/thumb_down.svg"),
        asset!("next", "adwaita/go-next-symbolic.svg"),
        asset!("pause", "adwaita/media-playback-pause-symbolic.svg"),
        asset!("rewind", "adwaita/media-seek-backward-symbolic.svg"),
        asset!("forward", "adwaita/media-seek-forward-symbolic.svg"),
        asset!("volume", "adwaita/audio-volume-high-symbolic.svg"),
        asset!("muted", "adwaita/audio-volume-muted-symbolic.svg"),
        asset!("fullscreen", "adwaita/view-fullscreen-symbolic.svg"),
        asset!("restore", "adwaita/view-restore-symbolic.svg"),
        asset!("back", "adwaita/go-previous-symbolic.svg"),
        asset!("sync", "adwaita/arrows-circle-rotated-symbolic.svg"),
        asset!("all", "adwaita/view-grid-symbolic.svg"),
        asset!("app-grid", "adwaita/view-app-grid-symbolic.svg"),
        asset!("library-symbolic", "adwaita/library-symbolic.svg"),
        asset!("play-symbolic", "adwaita/media-playback-start-symbolic.svg"),
        asset!("tag-add-symbolic", "adwaita/tag-add-symbolic.svg"),
        asset!("shopping-cart-symbolic", "adwaita/shopping-cart-symbolic.svg"),
        asset!("wallet", "adwaita/wallet-symbolic.svg"),
        asset!("game-pass", "game-pass.svg"),
        asset!("installed", "adwaita/document-save-symbolic.svg"),
        asset!("floppy-symbolic", "adwaita/floppy-symbolic.svg"),
        asset!("not-installed", "adwaita/document-save-crossed-symbolic.svg"),
        asset!("edit-copy-symbolic", "adwaita/edit-copy-symbolic.svg"),
        asset!(
            "cogged-wheel-system-symbolic",
            "adwaita/cogged-wheel-system-symbolic.svg"
        ),
        asset!("gamepad", "adwaita/input-gaming-symbolic.svg"),
        asset!(
            "game-buttons-symbolic",
            "adwaita/game-buttons-symbolic.svg"
        ),
        asset!("install", "adwaita/folder-download-symbolic.svg"),
        asset!(
            "document-open-symbolic",
            "adwaita/document-open-symbolic.svg"
        ),
        asset!("stop", "adwaita/media-playback-stop-symbolic.svg"),
        asset!("trash", "adwaita/user-trash-symbolic.svg"),
        asset!("this", "adwaita/computer-symbolic.svg"),
        asset!("other", "adwaita/drive-harddisk-symbolic.svg"),
        asset!("menu", "adwaita/org.gnome.Settings-symbolic.svg"),
        asset!("minimize", "adwaita/window-minimize-symbolic.svg"),
        asset!("maximize", "adwaita/window-maximize-symbolic.svg"),
        asset!("close", "adwaita/window-close-symbolic.svg"),
        asset!("search", "adwaita/edit-find-symbolic.svg"),
        asset!("edit-clear-symbolic", "adwaita/edit-clear-symbolic.svg"),
        asset!("empty-search", "adwaita/loupe-symbolic.svg"),
        asset!("play", "adwaita/media-playback-start-symbolic.svg"),
        asset!("external", "adwaita/adw-external-link-symbolic.svg"),
        asset!("store", "adwaita/org.gnome.Software-symbolic.svg"),
        asset!("steam", "steam.svg"),
        asset!("epic", "epicgames.svg"),
        asset!("epic_v2", "epicgames.svg"),
        asset!("gog", "gog.svg"),
        asset!("ea", "ea.svg"),
        asset!("ubisoft", "ubisoft.svg"),
        asset!("xbox", "xbox.svg"),
        asset!("wargaming", "wargaming.svg"),
        asset!("sideload", "adwaita/games-symbolic.svg"),
        asset!("emulated", "lucide/joystick.svg"),
        asset!("windows", "windows.svg"),
        asset!("linux", "linux.svg"),
    ]
    .into_iter()
    .collect()
}

pub fn icon(name: &'static str) -> Svg {
    let (color, size) = match name {
        "steam" => (0x66c0f4, 1.55),
        "epic" | "ubisoft" | "wargaming" => (0xf5f5f5, 1.55),
        "epic_v2" => (0x68d4ff, 1.55),
        "gog" => (0xc084fc, 1.55),
        "ea" => (0xff585d, 1.55),
        "xbox" => (0x107c10, 1.55),
        "sideload" => (0x9ff4bc, 1.45),
        "emulated" => (0xff6e6e, 1.45),
        "game-pass" => (0xf5f5f5, 1.55),
        "windows" => (0x00a4ef, 1.55),
        "linux" => (0xf6c94c, 1.55),
        "play" => (0x202020, 1.25),
        _ => (0xd8d8d8, 1.25),
    };
    svg()
        .path(name)
        .size(rems(size))
        .flex_none()
        .text_color(rgb(color))
}

pub fn mod_source_icon(source: &str) -> AnyElement {
    let asset = match source {
        "Raesir" => "source-raesir",
        "GameBanana" => "source-gamebanana",
        "Hexium" => "source-hexium",
        "Nexus Mods" => "source-nexus",
        "Thunderstore" => "source-thunderstore",
        "ModWorkshop" => "source-modworkshop",
        "Steam Workshop" => return icon("steam").into_any_element(),
        _ => return icon("mods").into_any_element(),
    };
    img(asset).size(rems(1.45)).object_fit(ObjectFit::Contain).into_any_element()
}

pub fn system_icon(platform: &str) -> Img {
    let platform = platform.to_ascii_lowercase();
    let name = if platform.contains("linux") {
        "tux"
    } else if platform.contains("mac") || platform.contains("darwin") || platform.contains("osx") {
        "macos"
    } else if platform.contains("xbox") {
        "xbox"
    } else {
        "windows"
    };
    img(name)
        .size(rems(1.55))
        .flex_none()
        .object_fit(ObjectFit::Contain)
}

pub fn rating_image(rating: &str) -> Option<&'static str> {
    let code = rating
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase();
    Some(match code.as_str() {
        "ESRBE" | "ESRBEVERYONE" => "esrb-e",
        "ESRBE10" | "ESRBE10PLUS" | "ESRBEVERYONE10" => "esrb-e10",
        "ESRBT" | "ESRBTEEN" => "esrb-t",
        "ESRBM" | "ESRBMATURE" | "ESRBMATURE17" => "esrb-m",
        "ESRBAO" | "ESRBADULTSONLY18" => "esrb-ao",
        "ESRBRP" | "ESRBRATINGPENDING" => "esrb-rp",
        "PEGI3" => "pegi-3",
        "PEGI7" => "pegi-7",
        "PEGI12" => "pegi-12",
        "PEGI16" => "pegi-16",
        "PEGI18" => "pegi-18",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::assets;

    #[test]
    fn edit_clear_symbolic_asset_is_registered() {
        let registry = assets();
        for name in ["edit-clear-symbolic", "floppy-symbolic"] {
            let bytes = registry
                .load(name)
                .unwrap_or_else(|| panic!("{name} should be registered"));
            let svg = std::str::from_utf8(&bytes).expect("SVG asset should be UTF-8");
            assert!(svg.contains("<svg"));
        }
    }
}
