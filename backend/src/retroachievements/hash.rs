use std::{
    ffi::{CStr, CString, c_char, c_int},
    path::Path,
};

unsafe extern "C" {
    fn raesir_rc_hash_file(out: *mut c_char, console_id: u32, path: *const c_char) -> c_int;
    fn raesir_rc_hash_candidates(
        path: *const c_char,
        consoles: *mut u8,
        hashes: *mut [c_char; 33],
        max: c_int,
    ) -> c_int;
}

const MAX_CANDIDATES: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub console: u32,
    pub hash: String,
}

fn c_path(path: &Path) -> Option<CString> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        CString::new(path.as_os_str().as_bytes()).ok()
    }
    #[cfg(not(unix))]
    {
        CString::new(path.to_str()?).ok()
    }
}

fn hash_text(raw: &[c_char; 33]) -> String {
    unsafe { CStr::from_ptr(raw.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

pub fn hash_file(console: u32, path: &Path) -> Option<String> {
    let path = c_path(path)?;
    let mut out = [0 as c_char; 33];
    let ok = unsafe { raesir_rc_hash_file(out.as_mut_ptr(), console, path.as_ptr()) };
    (ok != 0).then(|| hash_text(&out))
}

pub fn candidates(path: &Path) -> Vec<Candidate> {
    let Some(path) = c_path(path) else {
        return Vec::new();
    };
    let mut consoles = [0u8; MAX_CANDIDATES];
    let mut hashes = [[0 as c_char; 33]; MAX_CANDIDATES];
    let n = unsafe {
        raesir_rc_hash_candidates(
            path.as_ptr(),
            consoles.as_mut_ptr(),
            hashes.as_mut_ptr(),
            MAX_CANDIDATES as c_int,
        )
    };
    (0..n.clamp(0, MAX_CANDIDATES as c_int) as usize)
        .map(|i| Candidate {
            console: consoles[i] as u32,
            hash: hash_text(&hashes[i]),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABC_MD5: &str = "900150983cd24fb0d6963f7d28e17f72";

    #[test]
    fn hashes_gb_and_strips_nes_ines_header() {
        let dir = tempfile::tempdir().unwrap();
        let gb = dir.path().join("test.gb");
        std::fs::write(&gb, b"abc").unwrap();
        assert_eq!(hash_file(4, &gb).as_deref(), Some(ABC_MD5));

        let mut nes = b"NES\x1a\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        nes.extend_from_slice(b"abc");
        let nes_path = dir.path().join("game.nes");
        std::fs::write(&nes_path, &nes).unwrap();
        assert_eq!(hash_file(7, &nes_path).as_deref(), Some(ABC_MD5));
        assert_eq!(
            candidates(&nes_path),
            [Candidate {
                console: 7,
                hash: ABC_MD5.into(),
            }]
        );
        assert_eq!(hash_file(7, &dir.path().join("missing.nes")), None);
        assert!(candidates(&dir.path().join("missing.nes")).is_empty());
    }
}
