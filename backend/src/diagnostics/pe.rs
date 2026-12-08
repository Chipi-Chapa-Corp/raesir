use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

const MAX_DESCRIPTORS: usize = 512;

pub const MACHINE_X86: u16 = 0x14c;
pub const MACHINE_X64: u16 = 0x8664;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeInfo {
    pub machine: u16,
    pub imports: Vec<String>,
    pub stack_reserve: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeArch {
    X86,
    X64,
}

impl PeArch {
    pub fn from_machine(machine: u16) -> Option<Self> {
        match machine {
            MACHINE_X86 => Some(Self::X86),
            MACHINE_X64 => Some(Self::X64),
            _ => None,
        }
    }

    pub fn bits(self) -> u8 {
        match self {
            Self::X86 => 32,
            Self::X64 => 64,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::X86 => "32-bit",
            Self::X64 => "64-bit",
        }
    }
}

pub fn imports(path: &Path) -> io::Result<Vec<String>> {
    let mut file = File::open(path)?;
    imports_of(&mut file)
}

pub fn info(path: &Path) -> io::Result<PeInfo> {
    let mut file = File::open(path)?;
    info_of(&mut file)
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("not a PE file: {what}"))
}

fn u16_at(bytes: &[u8], offset: usize) -> io::Result<u16> {
    bytes
        .get(offset..offset + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| bad("short header"))
}

fn u32_at(bytes: &[u8], offset: usize) -> io::Result<u32> {
    bytes
        .get(offset..offset + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| bad("short header"))
}

struct Section {
    va: u32,
    size: u32,
    raw: u32,
}

struct Image {
    sections: Vec<Section>,
    image_base: u64,
}

impl Image {
    fn offset(&self, rva: u32) -> Option<u64> {
        self.sections
            .iter()
            .find(|s| rva >= s.va && rva - s.va < s.size)
            .map(|s| u64::from(rva - s.va) + u64::from(s.raw))
    }
}

fn read_at<R: Read + Seek>(reader: &mut R, at: u64, buf: &mut [u8]) -> io::Result<usize> {
    reader.seek(SeekFrom::Start(at))?;
    let mut read = 0;
    while read < buf.len() {
        match reader.read(&mut buf[read..])? {
            0 => break,
            n => read += n,
        }
    }
    Ok(read)
}

fn c_string<R: Read + Seek>(reader: &mut R, img: &Image, rva: u32) -> Option<String> {
    let mut buf = [0u8; 256];
    let n = read_at(reader, img.offset(rva)?, &mut buf).ok()?;
    let end = buf[..n].iter().position(|b| *b == 0)?;
    let name = std::str::from_utf8(&buf[..end]).ok()?;
    (!name.is_empty() && name.is_ascii()).then(|| name.to_ascii_lowercase())
}

struct Headers {
    img: Image,
    machine: u16,
    stack_reserve: u64,
    dirs: Vec<(u32, u32)>,
}

impl Headers {
    fn dir(&self, index: usize) -> (u32, u32) {
        self.dirs.get(index).copied().unwrap_or((0, 0))
    }
}

fn parse_headers<R: Read + Seek>(reader: &mut R) -> io::Result<Headers> {
    let mut dos = [0u8; 64];
    if read_at(reader, 0, &mut dos)? < 64 || &dos[..2] != b"MZ" {
        return Err(bad("no MZ header"));
    }
    let pe_offset = u64::from(u32_at(&dos, 0x3c)?);
    let mut head = vec![0u8; 4096];
    let n = read_at(reader, pe_offset, &mut head)?;
    head.truncate(n);
    if head.get(..4) != Some(b"PE\0\0".as_slice()) {
        return Err(bad("no PE signature"));
    }
    let machine = u16_at(&head, 4)?;
    let sections = usize::from(u16_at(&head, 6)?);
    let opt_size = usize::from(u16_at(&head, 20)?);
    let opt = 24;
    let (dirs_offset, count_offset, image_base, stack_reserve) = match u16_at(&head, opt)? {
        0x10b => (
            opt + 96,
            opt + 92,
            u64::from(u32_at(&head, opt + 28)?),
            u64::from(u32_at(&head, opt + 72)?),
        ),
        0x20b => {
            let lo = u64::from(u32_at(&head, opt + 24)?);
            let hi = u64::from(u32_at(&head, opt + 28)?);
            let stack =
                u64::from(u32_at(&head, opt + 72)?) | (u64::from(u32_at(&head, opt + 76)?) << 32);
            (opt + 112, opt + 108, lo | (hi << 32), stack)
        }
        _ => return Err(bad("unknown optional header")),
    };
    let dir_count = (u32_at(&head, count_offset)? as usize).min(16);
    let dirs = (0..dir_count)
        .map(|i| {
            Ok((
                u32_at(&head, dirs_offset + i * 8)?,
                u32_at(&head, dirs_offset + i * 8 + 4)?,
            ))
        })
        .collect::<io::Result<_>>()?;
    let table = opt + opt_size;
    let mut img = Image {
        sections: Vec::with_capacity(sections.min(96)),
        image_base,
    };
    for i in 0..sections.min(96) {
        let s = table + i * 40;
        let vsize = u32_at(&head, s + 8)?;
        let va = u32_at(&head, s + 12)?;
        let raw_size = u32_at(&head, s + 16)?;
        let raw = u32_at(&head, s + 20)?;
        img.sections.push(Section {
            va,
            size: vsize.max(raw_size),
            raw,
        });
    }
    Ok(Headers {
        img,
        machine,
        stack_reserve,
        dirs,
    })
}

pub fn imports_of<R: Read + Seek>(reader: &mut R) -> io::Result<Vec<String>> {
    let headers = parse_headers(reader)?;
    read_imports(reader, &headers)
}

pub fn info_of<R: Read + Seek>(reader: &mut R) -> io::Result<PeInfo> {
    let headers = parse_headers(reader)?;
    let imports = read_imports(reader, &headers)?;
    Ok(PeInfo {
        machine: headers.machine,
        imports,
        stack_reserve: headers.stack_reserve,
    })
}

fn read_imports<R: Read + Seek>(reader: &mut R, headers: &Headers) -> io::Result<Vec<String>> {
    let img = &headers.img;
    let (import_rva, _) = headers.dir(1);
    let (delay_rva, _) = headers.dir(13);
    let mut names = Vec::new();
    let mut add = |name: Option<String>| {
        if let Some(n) = name
            && !names.contains(&n)
        {
            names.push(n);
        }
    };
    if let Some(at) = (import_rva != 0).then(|| img.offset(import_rva)).flatten() {
        for i in 0..MAX_DESCRIPTORS {
            let mut desc = [0u8; 20];
            if read_at(reader, at + (i * 20) as u64, &mut desc)? < 20
                || desc.iter().all(|b| *b == 0)
            {
                break;
            }
            add(c_string(reader, img, u32_at(&desc, 12)?));
        }
    }
    if let Some(at) = (delay_rva != 0).then(|| img.offset(delay_rva)).flatten() {
        for i in 0..MAX_DESCRIPTORS {
            let mut desc = [0u8; 32];
            if read_at(reader, at + (i * 32) as u64, &mut desc)? < 32
                || desc.iter().all(|b| *b == 0)
            {
                break;
            }
            let attrs = u32_at(&desc, 0)?;
            let name_addr = u32_at(&desc, 4)?;
            let rva = if attrs & 1 != 0 {
                name_addr
            } else {
                match u64::from(name_addr).checked_sub(img.image_base) {
                    Some(diff) => u32::try_from(diff).unwrap_or(0),
                    None => continue,
                }
            };
            add(c_string(reader, img, rva));
        }
    }
    Ok(names)
}

#[cfg(test)]
pub(crate) fn build_test_pe(machine: u16, dlls: &[&str], delay_dlls: &[&str]) -> Vec<u8> {
    let pe_offset: usize = 0x80;
    let is_64 = machine == MACHINE_X64;
    let opt_size: usize = if is_64 { 240 } else { 224 };
    let section_raw: usize = 0x200;
    let section_va: u32 = 0x1000;

    let mut rdata = Vec::new();
    let import_rva = if dlls.is_empty() {
        0u32
    } else {
        section_va
    };
    let import_table_size = if dlls.is_empty() {
        0
    } else {
        (dlls.len() + 1) * 20
    };
    rdata.resize(import_table_size, 0);

    let delay_offset = rdata.len();
    let delay_rva = if delay_dlls.is_empty() {
        0u32
    } else {
        section_va + delay_offset as u32
    };
    let delay_table_size = if delay_dlls.is_empty() {
        0
    } else {
        (delay_dlls.len() + 1) * 32
    };
    rdata.resize(delay_offset + delay_table_size, 0);

    for (i, dll) in dlls.iter().enumerate() {
        let name_rva = section_va + rdata.len() as u32;
        rdata.extend_from_slice(dll.as_bytes());
        rdata.push(0);
        let desc = i * 20;
        rdata[desc + 12..desc + 16].copy_from_slice(&name_rva.to_le_bytes());
    }
    for (i, dll) in delay_dlls.iter().enumerate() {
        let name_rva = section_va + rdata.len() as u32;
        rdata.extend_from_slice(dll.as_bytes());
        rdata.push(0);
        let desc = delay_offset + i * 32;
        rdata[desc..desc + 4].copy_from_slice(&1u32.to_le_bytes());
        rdata[desc + 4..desc + 8].copy_from_slice(&name_rva.to_le_bytes());
    }

    let mut image = vec![0u8; section_raw + rdata.len()];
    image[0..2].copy_from_slice(b"MZ");
    image[0x3c..0x40].copy_from_slice(&(pe_offset as u32).to_le_bytes());
    image[pe_offset..pe_offset + 4].copy_from_slice(b"PE\0\0");
    image[pe_offset + 4..pe_offset + 6].copy_from_slice(&machine.to_le_bytes());
    image[pe_offset + 6..pe_offset + 8].copy_from_slice(&1u16.to_le_bytes());
    image[pe_offset + 20..pe_offset + 22].copy_from_slice(&(opt_size as u16).to_le_bytes());

    let opt = pe_offset + 24;
    let magic: u16 = if is_64 { 0x20b } else { 0x10b };
    image[opt..opt + 2].copy_from_slice(&magic.to_le_bytes());
    let (dirs_off, count_off) = if is_64 {
        image[opt + 72..opt + 80].copy_from_slice(&(2u64 * 1024 * 1024).to_le_bytes());
        (opt + 112, opt + 108)
    } else {
        image[opt + 72..opt + 76].copy_from_slice(&(2u32 * 1024 * 1024).to_le_bytes());
        (opt + 96, opt + 92)
    };
    image[count_off..count_off + 4].copy_from_slice(&16u32.to_le_bytes());
    image[dirs_off + 8..dirs_off + 12].copy_from_slice(&import_rva.to_le_bytes());
    image[dirs_off + 13 * 8..dirs_off + 13 * 8 + 4].copy_from_slice(&delay_rva.to_le_bytes());

    let sec = opt + opt_size;
    let rdata_len = rdata.len() as u32;
    image[sec + 8..sec + 12].copy_from_slice(&rdata_len.to_le_bytes());
    image[sec + 12..sec + 16].copy_from_slice(&section_va.to_le_bytes());
    image[sec + 16..sec + 20].copy_from_slice(&rdata_len.to_le_bytes());
    image[sec + 20..sec + 24].copy_from_slice(&(section_raw as u32).to_le_bytes());
    image[section_raw..section_raw + rdata.len()].copy_from_slice(&rdata);
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn parses_pe64_and_pe32_imports_and_delay_loads() {
        let pe64 = build_test_pe(
            MACHINE_X64,
            &["KERNEL32.dll", "dxgi.dll", "MSVCP140.dll"],
            &["d3d12.dll", "dxgi.dll"],
        );
        let parsed = info_of(&mut Cursor::new(&pe64)).unwrap();
        assert_eq!(parsed.machine, MACHINE_X64);
        assert_eq!(PeArch::from_machine(parsed.machine), Some(PeArch::X64));
        assert_eq!(
            parsed.imports,
            vec!["kernel32.dll", "dxgi.dll", "msvcp140.dll", "d3d12.dll"]
        );

        let pe32 = build_test_pe(MACHINE_X86, &["d3d9.dll"], &[]);
        let parsed32 = info_of(&mut Cursor::new(&pe32)).unwrap();
        assert_eq!(parsed32.machine, MACHINE_X86);
        assert_eq!(PeArch::from_machine(parsed32.machine), Some(PeArch::X86));
        assert_eq!(parsed32.imports, vec!["d3d9.dll"]);
    }

    #[test]
    fn rejects_non_pe_files() {
        let mut cur = Cursor::new(b"\x7fELFnot a pe file");
        assert!(info_of(&mut cur).is_err());
    }
}
