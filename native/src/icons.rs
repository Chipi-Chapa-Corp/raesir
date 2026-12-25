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
        asset!("eye-off", "lucide/eye-off.svg"),
        asset!("save", "lucide/save.svg"),
        asset!("clock", "lucide/clock.svg"),
        asset!("languages", "lucide/languages.svg"),
        asset!("accessibility", "lucide/accessibility.svg"),
        asset!("stop", "lucide/square-filled.svg"),
        asset!("ellipsis", "lucide/ellipsis.svg"),
        asset!("tux", "tux.png"),
        asset!("macos", "macos.svg"),
        asset!("spinner", "lucide/loader-circle.svg"),
        asset!("mods", "lucide/puzzle.svg"),
        asset!("edit", "lucide/pencil.svg"),
        asset!("note", "lucide/notebook-pen.svg"),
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
        asset!("check", "lucide/check.svg"),
        asset!("verified-symbolic", "lucide/circle-check.svg"),
        asset!("face-sad-symbolic", "lucide/frown.svg"),
        asset!("emote-sick", "lucide/meh.svg"),
        asset!("face-smile-big-symbolic", "lucide/smile.svg"),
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
        asset!("star", "lucide/star-filled.svg"),
        asset!("star-empty", "lucide/star.svg"),
        asset!("age", "lucide/shield.svg"),
        asset!("cloud", "lucide/cloud-download.svg"),
        asset!("warning", "lucide/triangle-alert.svg"),
        asset!("expand", "lucide/chevron-down.svg"),
        asset!("collapse", "lucide/chevron-up.svg"),
        asset!("more", "lucide/plus.svg"),
        asset!("achievement-more", "lucide/ellipsis.svg"),
        asset!("rare", "lucide/zap.svg"),
        asset!("thumb-up", "lucide/thumbs-up.svg"),
        asset!("thumb-down", "lucide/thumbs-down.svg"),
        asset!("next", "lucide/chevron-right.svg"),
        asset!("pause", "lucide/pause.svg"),
        asset!("rewind", "lucide/rewind.svg"),
        asset!("forward", "lucide/fast-forward.svg"),
        asset!("volume", "lucide/volume-2.svg"),
        asset!("muted", "lucide/volume-x.svg"),
        asset!("fullscreen", "lucide/maximize.svg"),
        asset!("restore", "lucide/minimize.svg"),
        asset!("back", "lucide/chevron-left.svg"),
        asset!("sync", "lucide/refresh-cw.svg"),
        asset!("all", "lucide/layout-grid.svg"),
        asset!("library-symbolic", "lucide/library.svg"),
        asset!("play-symbolic", "lucide/play-filled.svg"),
        asset!("tag-add-symbolic", "lucide/tag.svg"),
        asset!("shopping-cart-symbolic", "lucide/shopping-cart.svg"),
        asset!("game-pass", "game-pass.svg"),
        asset!("installed", "lucide/hard-drive-download.svg"),
        asset!("not-installed", "lucide/cloud.svg"),
        asset!("edit-copy-symbolic", "lucide/copy.svg"),
        asset!("cogged-wheel-system-symbolic", "lucide/settings.svg"),
        asset!("gamepad", "lucide/gamepad-2.svg"),
        asset!("game-buttons-symbolic", "lucide/gamepad.svg"),
        asset!("install", "lucide/download.svg"),
        asset!("document-open-symbolic", "lucide/folder-open.svg"),
        asset!("trash", "lucide/trash-2.svg"),
        asset!("this", "lucide/monitor.svg"),
        asset!("other", "lucide/hard-drive.svg"),
        asset!("menu", "lucide/settings.svg"),
        asset!("minimize", "lucide/minus.svg"),
        asset!("maximize", "lucide/square.svg"),
        asset!("close", "lucide/x.svg"),
        asset!("search", "lucide/search.svg"),
        asset!("edit-clear-symbolic", "lucide/circle-x.svg"),
        asset!("empty-search", "lucide/search-x.svg"),
        asset!("play", "lucide/play-filled.svg"),
        asset!("external", "lucide/external-link.svg"),
        asset!("store", "lucide/store.svg"),
        asset!("steam", "steam.svg"),
        asset!("epic", "epicgames.svg"),
        asset!("epic_v2", "epicgames.svg"),
        asset!("gog", "gog.svg"),
        asset!("ea", "ea.svg"),
        asset!("ubisoft", "ubisoft.svg"),
        asset!("xbox", "xbox.svg"),
        asset!("wargaming", "wargaming.svg"),
        asset!("sideload", "lucide/gamepad-2.svg"),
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
        "maximize" => (0xd8d8d8, 1.),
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
        for name in ["edit-clear-symbolic", "star"] {
            let bytes = registry
                .load(name)
                .unwrap_or_else(|| panic!("{name} should be registered"));
            let svg = std::str::from_utf8(&bytes).expect("SVG asset should be UTF-8");
            assert!(svg.contains("<svg"));
        }
    }
}
