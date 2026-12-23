use crate::{adapters, ea, epic, model::*, steam};

pub fn scan(
    options: &ScanOptions,
    owned: &OwnedLibrary,
    online: &[EpicOnlineLibrary],
    previous: Option<&Report>,
) -> Report {
    let mut report = steam::scan(options, owned, previous);
    let (roots, homes, mut prefixes) = crate::discovery::roots_homes_prefixes(&report);
    for (id, client) in [
        ("ea", "EA app"),
        ("ubisoft", "Ubisoft Connect"),
        ("wargaming", "Wargaming Game Center"),
    ] {
        if let Some(raw) = options.provider_paths.get(id) {
            let path = std::path::PathBuf::from(raw);
            if path.is_dir() {
                let drive_c = if path.join("drive_c").is_dir() {
                    Some(path.join("drive_c"))
                } else if path.join("pfx/drive_c").is_dir() {
                    Some(path.join("pfx/drive_c"))
                } else {
                    None
                };
                prefixes.push(crate::discovery::Location {
                    path,
                    os: Os::host(),
                    local: true,
                    client: client.into(),
                    drive_c,
                });
            }
        }
    }
    let ((epic, epic_warnings), (ea, ea_warnings)) = std::thread::scope(|scope| {
        let ea = scope.spawn(|| ea::scan(&report, previous.map(|r| &r.ea), &prefixes));
        let epic = epic::scan(
            options,
            &report,
            online,
            previous.map(|r| &r.epic),
            &prefixes,
        );
        let ea = ea.join().unwrap_or_else(|_| {
            (
                EaReport::default(),
                vec!["EA library scan stopped unexpectedly.".into()],
            )
        });
        (epic, ea)
    });
    report.epic = epic;
    report.warnings.extend(epic_warnings);
    report.ea = ea;
    report.warnings.extend(ea_warnings);
    let (catalog, warnings) =
        adapters::scan_with_locations(options, &report, previous, roots, homes, prefixes);
    report.catalog = catalog;
    steam::userdata::hydrate_play_history(&mut report);
    crate::catalog::remove_host_mount_aliases(&mut report.catalog);
    report.linux_systems = crate::linux_support::scan(&report);
    crate::catalog::hydrate_os(&mut report);
    crate::catalog::hydrate_install_actions(&mut report);
    report.scanned_at = crate::util::unix_now();
    report.warnings.extend(warnings);
    report.warnings.sort();
    report.warnings.dedup();
    report
}
