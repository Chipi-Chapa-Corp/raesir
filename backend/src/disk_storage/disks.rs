use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    pub point: PathBuf,
    pub fs: String,
    pub source: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disk {
    pub mount: PathBuf,
    pub fs: String,
    pub source: String,
    pub label: String,
    pub total: u64,
    pub free: u64,
}

impl Disk {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }

    pub fn used_fraction(&self) -> f32 {
        if self.total == 0 {
            return 0.;
        }
        (self.used() as f64 / self.total as f64).clamp(0., 1.) as f32
    }

    pub fn display_name(&self) -> String {
        if !self.label.trim().is_empty() {
            return format!("{} ({})", self.label.trim(), self.mount.display());
        }
        self.mount.display().to_string()
    }
}

#[cfg_attr(windows, allow(dead_code))]
const PSEUDO_FS: [&str; 22] = [
    "proc",
    "sysfs",
    "tmpfs",
    "devtmpfs",
    "devpts",
    "cgroup",
    "cgroup2",
    "mqueue",
    "debugfs",
    "tracefs",
    "securityfs",
    "pstore",
    "efivarfs",
    "bpf",
    "configfs",
    "fusectl",
    "hugetlbfs",
    "autofs",
    "binfmt_misc",
    "ramfs",
    "nsfs",
    "overlay",
];

pub fn mounts() -> Vec<Mount> {
    #[cfg(not(windows))]
    {
        std::fs::read_to_string("/proc/self/mountinfo")
            .map(|text| parse_mountinfo(&text))
            .unwrap_or_default()
    }
    #[cfg(windows)]
    {
        let mut out = Vec::new();
        for letter in b'A'..=b'Z' {
            let root = PathBuf::from(format!("{}:\\", letter as char));
            if root.exists() {
                out.push(Mount {
                    point: root.clone(),
                    fs: "NTFS".into(),
                    source: root.to_string_lossy().into_owned(),
                    label: String::new(),
                });
            }
        }
        out
    }
}

#[cfg_attr(windows, allow(dead_code))]
pub fn parse_mountinfo(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let (left, right) = line.split_once(" - ")?;
            let point = left.split(' ').nth(4)?;
            let mut right = right.split(' ');
            let fs = right.next()?;
            let source = right.next()?;
            let pseudo =
                PSEUDO_FS.contains(&fs) || fs.starts_with("fuse.") || fs == "squashfs";
            (!pseudo).then(|| Mount {
                point: PathBuf::from(unescape_octal(point)),
                fs: fs.to_owned(),
                source: unescape_octal(source),
                label: String::new(),
            })
        })
        .collect()
}

#[cfg_attr(windows, allow(dead_code))]
fn unescape_octal(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && b.get(i + 1..i + 4)
                .is_some_and(|d| d.iter().all(|c| (b'0'..=b'7').contains(c)))
        {
            let v = (b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0');
            out.push(v);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn mount_of<'a>(mounts: &'a [Mount], path: &Path) -> Option<&'a Mount> {
    let real = path
        .ancestors()
        .find_map(|p| std::fs::canonicalize(p).ok())?;
    mounts
        .iter()
        .filter(|m| real.starts_with(&m.point))
        .max_by_key(|m| m.point.as_os_str().len())
}

pub fn locate(mounts: &[Mount], path: &Path, disks: &mut Vec<Disk>) -> Option<usize> {
    let mount = mount_of(mounts, path)?;
    if let Some(idx) = disks
        .iter()
        .position(|d| d.source == mount.source && d.fs == mount.fs)
    {
        return Some(idx);
    }
    let shortest = mounts
        .iter()
        .filter(|m| m.source == mount.source && m.fs == mount.fs)
        .map(|m| m.point.clone())
        .min_by_key(|p| p.as_os_str().len())
        .unwrap_or_else(|| mount.point.clone());
    let (total, free) = disk_space(&mount.point)?;
    disks.push(Disk {
        mount: shortest,
        fs: mount.fs.clone(),
        source: mount.source.clone(),
        label: mount.label.clone(),
        total,
        free,
    });
    Some(disks.len() - 1)
}

#[cfg(unix)]
pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), stat.as_mut_ptr()) };
    if rc != 0 {
        return None;
    }
    let stat = unsafe { stat.assume_init() };
    let block_size = if stat.f_frsize > 0 {
        stat.f_frsize as u128
    } else {
        stat.f_bsize as u128
    };
    let total = (stat.f_blocks as u128).saturating_mul(block_size) as u64;
    let free = (stat.f_bavail as u128).saturating_mul(block_size) as u64;
    Some((total, free))
}

#[cfg(not(unix))]
pub fn disk_space(_path: &Path) -> Option<(u64, u64)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mountinfo_filters_pseudo_fs_and_deduplicates_btrfs_subvolumes() {
        let sample = "\
32 2 0:29 /@ / rw,noatime shared:1 - btrfs /dev/mapper/root rw,subvol=/@
58 32 0:29 /@home /home rw,noatime shared:195 - btrfs /dev/mapper/root rw,subvol=/@home
24 32 0:22 / /proc rw - proc proc rw
249 32 259:8 / /mnt/Game\\040Drive rw,noatime shared:213 - ext4 /dev/nvme1n1p1 rw
402 383 0:83 / /run/user/1000/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw
";
        let parsed = parse_mountinfo(sample);
        let points: Vec<&str> = parsed.iter().map(|m| m.point.to_str().unwrap()).collect();
        assert_eq!(points, vec!["/", "/home", "/mnt/Game Drive"]);
        assert_eq!(parsed[2].source, "/dev/nvme1n1p1");

        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let mounts = vec![
            Mount {
                point: root.join("a"),
                fs: "btrfs".into(),
                source: "/dev/shared".into(),
                label: String::new(),
            },
            Mount {
                point: root.join("b"),
                fs: "btrfs".into(),
                source: "/dev/shared".into(),
                label: String::new(),
            },
        ];
        let mut disks = Vec::new();
        let ia = locate(&mounts, &a.join("nested"), &mut disks).unwrap();
        let ib = locate(&mounts, &b, &mut disks).unwrap();
        assert_eq!(ia, ib);
        assert_eq!(disks.len(), 1);
    }
}
