pub fn verb_for_dll(dll: &str) -> Option<&'static str> {
    let lower = dll.to_ascii_lowercase();
    let name = lower.strip_suffix(".dll").unwrap_or(&lower);
    let exact = match name {
        "vcruntime140"
        | "vcruntime140_1"
        | "msvcp140"
        | "msvcp140_1"
        | "msvcp140_2"
        | "msvcp140_atomic_wait"
        | "msvcp140_codecvt_ids"
        | "concrt140"
        | "vccorlib140"
        | "vcomp140"
        | "vcamp140"
        | "mfc140"
        | "mfc140u"
        | "mfcm140"
        | "mfcm140u" => "vcrun2022",
        "msvcr120" | "msvcp120" | "vcomp120" | "vccorlib120" | "mfc120" | "mfc120u" => "vcrun2013",
        "msvcr110" | "msvcp110" | "vcomp110" | "mfc110" | "mfc110u" => "vcrun2012",
        "msvcr100" | "msvcp100" | "vcomp100" | "mfc100" | "mfc100u" => "vcrun2010",
        "msvcr90" | "msvcp90" | "mfc90" | "mfc90u" => "vcrun2008",
        "msvcr80" | "msvcp80" | "mfc80" | "mfc80u" => "vcrun2005",
        "msvcr71" | "msvcp71" | "mfc71" | "mfc71u" => "vcrun2003",
        "msvcp60" | "mfc42" | "mfc42u" => "mfc42",
        "msvbvm60" => "vb6run",
        "d3dcompiler_43" => "d3dcompiler_43",
        "d3dcompiler_46" | "d3dcompiler_47" => "d3dcompiler_47",
        "d3dx11_42" | "d3dx11_43" => "d3dx11_43",
        "physxloader"
        | "physxcore"
        | "physxcooking"
        | "physxdevice"
        | "physxextensions"
        | "cudart32_30_9"
        | "cudart64_30_9" => "physx",
        "openal32" | "wrap_oal" => "openal",
        "xnafx40_redist" => "xna40",
        _ => "",
    };
    if !exact.is_empty() {
        return Some(exact);
    }
    if name.starts_with("api-ms-win-crt-") || name == "ucrtbase" {
        return Some("vcrun2022");
    }
    if name.starts_with("d3dx9_") {
        return Some("d3dx9");
    }
    if name.starts_with("d3dx10_") {
        return Some("d3dx10");
    }
    if ["xactengine", "x3daudio", "xapofx"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        || name
            .strip_prefix("xaudio2_")
            .is_some_and(|v| v.parse::<u8>().is_ok_and(|n| n <= 7))
    {
        return Some("xact");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::verb_for_dll;

    #[test]
    fn maps_common_redistributables_to_winetricks_verbs() {
        assert_eq!(verb_for_dll("MSVCP140.dll"), Some("vcrun2022"));
        assert_eq!(verb_for_dll("VCRUNTIME140_1.dll"), Some("vcrun2022"));
        assert_eq!(verb_for_dll("api-ms-win-crt-heap-l1-1-0.dll"), Some("vcrun2022"));
        assert_eq!(verb_for_dll("msvcr120.dll"), Some("vcrun2013"));
        assert_eq!(verb_for_dll("d3dx9_43.dll"), Some("d3dx9"));
        assert_eq!(verb_for_dll("d3dx10_43.dll"), Some("d3dx10"));
        assert_eq!(verb_for_dll("d3dx11_43.dll"), Some("d3dx11_43"));
        assert_eq!(verb_for_dll("d3dcompiler_47.dll"), Some("d3dcompiler_47"));
        assert_eq!(verb_for_dll("XAudio2_7.dll"), Some("xact"));
        assert_eq!(verb_for_dll("PhysXLoader.dll"), Some("physx"));
        assert_eq!(verb_for_dll("OpenAL32.dll"), Some("openal"));
    }

    #[test]
    fn ignores_builtin_and_game_dlls() {
        assert_eq!(verb_for_dll("kernel32.dll"), None);
        assert_eq!(verb_for_dll("xaudio2_9.dll"), None);
        assert_eq!(verb_for_dll("UnityPlayer.dll"), None);
    }
}
