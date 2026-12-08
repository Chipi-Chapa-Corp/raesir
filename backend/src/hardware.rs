use crate::details::Requirement;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostHardware {
    pub cpu: String,
    pub gpu: Option<String>,
    pub ram_gb: u32,
    pub vram_gb: Option<u32>,
    pub cpu_score: Option<u32>,
    pub gpu_score: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FitVerdict {
    Great,
    Playable,
    BelowMinimum,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerformanceFit {
    pub verdict: FitVerdict,
    pub label: String,
    pub host_summary: String,
}

pub fn host() -> &'static HostHardware {
    static HOST: OnceLock<HostHardware> = OnceLock::new();
    HOST.get_or_init(detect_host)
}

fn detect_host() -> HostHardware {
    let mut system = System::new_with_specifics(
        RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing())
            .with_memory(MemoryRefreshKind::nothing().with_ram()),
    );
    system.refresh_cpu_list(CpuRefreshKind::nothing());
    system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
    let cpu = system
        .cpus()
        .first()
        .map(|c| clean_hardware_name(c.brand()))
        .unwrap_or_default();
    let ram_gb = ((system.total_memory() as f64) / (1024.0 * 1024.0 * 1024.0)).round() as u32;
    let (gpu, vram_gb) = detect_gpu();
    let cpu_score = score_cpu(&cpu);
    let gpu_score = gpu.as_deref().and_then(score_gpu);
    HostHardware {
        cpu,
        gpu,
        ram_gb,
        vram_gb,
        cpu_score,
        gpu_score,
    }
}

fn clean_hardware_name(raw: &str) -> String {
    raw.replace("(R)", "")
        .replace("(TM)", "")
        .replace("Processor", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(target_os = "linux")]
fn detect_gpu() -> (Option<String>, Option<u32>) {
    let mut best_name: Option<String> = None;
    let mut best_score = 0u32;
    if let Ok(output) = std::process::Command::new("lspci").output()
        && output.status.success()
    {
        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines() {
            let lower = line.to_ascii_lowercase();
            if !(lower.contains("vga compatible controller")
                || lower.contains("3d controller")
                || lower.contains("display controller"))
            {
                continue;
            }
            let Some((_, desc)) = line.split_once(": ") else {
                continue;
            };
            let cleaned = extract_lspci_gpu(desc);
            let score = score_gpu(&cleaned).unwrap_or(1);
            if score >= best_score {
                best_score = score;
                best_name = Some(cleaned);
            }
        }
    }
    let mut best_vram_bytes = 0u64;
    if let Ok(entries) = std::fs::read_dir("/sys/class/drm") {
        for entry in entries.flatten() {
            let path = entry.path().join("device/mem_info_vram_total");
            if let Ok(text) = std::fs::read_to_string(path)
                && let Ok(bytes) = text.trim().parse::<u64>()
            {
                best_vram_bytes = best_vram_bytes.max(bytes);
            }
        }
    }
    let vram_gb = (best_vram_bytes > 0)
        .then(|| ((best_vram_bytes as f64) / (1024.0 * 1024.0 * 1024.0)).round() as u32);
    (best_name, vram_gb)
}

#[cfg(target_os = "windows")]
fn detect_gpu() -> (Option<String>, Option<u32>) {
    let mut best_name: Option<String> = None;
    let mut best_score = 0u32;
    let mut best_vram = None;
    if let Ok(output) = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "Get-CimInstance Win32_VideoController | ForEach-Object { \"$($_.Name)|$($_.AdapterRAM)\" }",
        ])
        .output()
        && output.status.success()
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let (name, ram) = line.split_once('|').unwrap_or((line, ""));
            let cleaned = clean_hardware_name(name);
            if cleaned.is_empty() {
                continue;
            }
            let score = score_gpu(&cleaned).unwrap_or(1);
            if score >= best_score {
                best_score = score;
                best_name = Some(cleaned);
                best_vram = ram
                    .trim()
                    .parse::<u64>()
                    .ok()
                    .filter(|&b| b > 0)
                    .map(|b| ((b as f64) / (1024.0 * 1024.0 * 1024.0)).round() as u32);
            }
        }
    }
    (best_name, best_vram)
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn detect_gpu() -> (Option<String>, Option<u32>) {
    (None, None)
}

fn extract_lspci_gpu(desc: &str) -> String {
    let mut brackets = Vec::new();
    let mut rest = desc;
    while let Some(start) = rest.find('[') {
        let after = &rest[start + 1..];
        let Some(end) = after.find(']') else { break };
        let inside = after[..end].trim();
        if !inside.is_empty() && !inside.starts_with("rev ") {
            brackets.push(inside.to_owned());
        }
        rest = &after[end + 1..];
    }
    if let Some(best) = brackets
        .iter()
        .max_by_key(|item| score_gpu(item).unwrap_or(0))
        .filter(|item| score_gpu(item).is_some())
    {
        return clean_hardware_name(best);
    }
    clean_hardware_name(desc.split("(rev").next().unwrap_or(desc))
}

impl HostHardware {
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.cpu.is_empty() {
            parts.push(self.cpu.clone());
        }
        if let Some(gpu) = &self.gpu {
            parts.push(gpu.clone());
        }
        if self.ram_gb > 0 {
            parts.push(format!("{} GB RAM", self.ram_gb));
        }
        parts.join(" · ")
    }
}

#[derive(Default)]
struct ParsedSpec {
    ram_gb: Option<u32>,
    vram_gb: Option<u32>,
    gpu_score: Option<u32>,
    cpu_score: Option<u32>,
}

pub fn evaluate_fit(requirements: &[Requirement]) -> Option<PerformanceFit> {
    evaluate_fit_for(host(), requirements)
}

pub fn evaluate_fit_for(
    hardware: &HostHardware,
    requirements: &[Requirement],
) -> Option<PerformanceFit> {
    if hardware.ram_gb == 0 && hardware.gpu_score.is_none() && hardware.cpu_score.is_none() {
        return None;
    }
    let req = requirements
        .iter()
        .find(|r| {
            let p = r.platform.to_ascii_lowercase();
            cfg!(target_os = "linux") && p.contains("linux")
                || p.contains("windows")
                || p.contains("pc")
        })
        .or_else(|| requirements.first())?;
    let min = parse_spec(&req.minimum);
    let rec = parse_spec(&req.recommended);
    let min_cmp = compare_spec(hardware, &min);
    let rec_cmp = compare_spec(hardware, &rec);

    let verdict = if min_cmp == Some(false) {
        FitVerdict::BelowMinimum
    } else if rec_cmp == Some(true) {
        FitVerdict::Great
    } else if min_cmp == Some(true) {
        FitVerdict::Playable
    } else {
        return None;
    };

    let label = match verdict {
        FitVerdict::Great => "Should play great on this PC",
        FitVerdict::Playable => "Meets minimum requirements",
        FitVerdict::BelowMinimum => "Below minimum requirements",
    };

    Some(PerformanceFit {
        verdict,
        label: label.into(),
        host_summary: hardware.summary(),
    })
}

fn compare_spec(hw: &HostHardware, spec: &ParsedSpec) -> Option<bool> {
    let mut checks = 0u8;
    let mut passed = true;
    if let Some(req_ram) = spec.ram_gb
        && hw.ram_gb > 0
    {
        checks += 1;
        if hw.ram_gb < req_ram {
            passed = false;
        }
    }
    if let (Some(hw_gpu), Some(req_gpu)) = (hw.gpu_score, spec.gpu_score) {
        checks += 1;
        if hw_gpu < req_gpu {
            passed = false;
        }
    } else if let (Some(hw_vram), Some(req_vram)) = (hw.vram_gb, spec.vram_gb) {
        checks += 1;
        if hw_vram < req_vram {
            passed = false;
        }
    }
    if let (Some(hw_cpu), Some(req_cpu)) = (hw.cpu_score, spec.cpu_score) {
        checks += 1;
        if hw_cpu < req_cpu {
            passed = false;
        }
    }
    (checks > 0).then_some(passed)
}

fn parse_spec(text: &str) -> ParsedSpec {
    let mut spec = ParsedSpec::default();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        let value = line.split_once(':').map_or(line, |(_, v)| v.trim());
        if lower.starts_with("memory") || lower.starts_with("ram") {
            spec.ram_gb = spec.ram_gb.or_else(|| parse_gb(value));
        } else if lower.starts_with("graphics")
            || lower.starts_with("video")
            || lower.starts_with("gpu")
        {
            spec.gpu_score = spec.gpu_score.or_else(|| best_gpu_in_alternatives(value));
            spec.vram_gb = spec.vram_gb.or_else(|| parse_gb(value));
        } else if lower.starts_with("processor") || lower.starts_with("cpu") {
            spec.cpu_score = spec.cpu_score.or_else(|| best_cpu_in_alternatives(value));
        }
    }
    if spec.ram_gb.is_none()
        && let Some(ram) = extract_labeled_gb(text, "ram")
    {
        spec.ram_gb = Some(ram);
    }
    if spec.gpu_score.is_none() {
        spec.gpu_score = best_gpu_in_alternatives(text);
    }
    if spec.cpu_score.is_none() {
        spec.cpu_score = best_cpu_in_alternatives(text);
    }
    spec
}

fn parse_gb(text: &str) -> Option<u32> {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let num: u32 = lower[start..i].parse().ok()?;
            let tail = lower[i..].trim_start();
            if tail.starts_with("gb") || tail.starts_with("gib") {
                return Some(num);
            }
            if tail.starts_with("mb") || tail.starts_with("mib") {
                return Some((num + 512) / 1024);
            }
        } else {
            i += 1;
        }
    }
    None
}

fn extract_labeled_gb(text: &str, label: &str) -> Option<u32> {
    let lower = text.to_ascii_lowercase();
    let pos = lower.find(label)?;
    let window_start = pos.saturating_sub(14);
    let window_end = (pos + 14).min(lower.len());
    parse_gb(&lower[window_start..window_end])
}

fn best_gpu_in_alternatives(text: &str) -> Option<u32> {
    text.split(&['/', ',', '|', ';'][..])
        .flat_map(|part| part.split(" or "))
        .filter_map(score_gpu)
        .min()
}

fn best_cpu_in_alternatives(text: &str) -> Option<u32> {
    text.split(&['/', ',', '|', ';'][..])
        .flat_map(|part| part.split(" or "))
        .filter_map(score_cpu)
        .min()
}

pub fn score_gpu(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    let ti = tokens.contains(&"ti");
    let super_card = tokens.contains(&"super");
    let xt = tokens.contains(&"xt");
    let xtx = tokens.contains(&"xtx");
    let bonus = u32::from(ti) * 14 + u32::from(super_card) * 10 + u32::from(xt) * 12 + u32::from(xtx) * 24;

    for (idx, &tok) in tokens.iter().enumerate() {
        if tok == "rtx" || tok == "gtx" {
            let model = tokens.get(idx + 1).and_then(|t| parse_leading_u32(t))?;
            let base = match model {
                5090 => 320,
                5080 => 285,
                5070 => 245,
                5060 => 195,
                4090 => 295,
                4080 => 260,
                4070 => 220,
                4060 => 165,
                3090 => 230,
                3080 => 210,
                3070 => 180,
                3060 => 142,
                3050 => 105,
                2080 => 165,
                2070 => 145,
                2060 => 125,
                1660 => 105,
                1650 => 82,
                1080 => 135,
                1070 => 112,
                1060 => 90,
                1050 => 64,
                980 => 100,
                970 => 84,
                960 => 64,
                950 => 52,
                780 => 78,
                770 => 66,
                760 => 56,
                750 => 46,
                680 => 58,
                670 => 52,
                660 => 44,
                650 => 34,
                _ => continue,
            };
            return Some(base + bonus);
        }
        if tok == "rx" {
            let model = tokens.get(idx + 1).and_then(|t| parse_leading_u32(t))?;
            let base = match model {
                9070 => 255,
                9060 => 190,
                7900 => 255,
                7800 => 205,
                7700 => 178,
                7600 => 140,
                6950 => 225,
                6900 => 210,
                6800 => 192,
                6750 => 168,
                6700 => 155,
                6650 => 138,
                6600 => 124,
                6500 => 88,
                6400 => 70,
                5700 => 138,
                5600 => 116,
                5500 => 88,
                590 => 92,
                580 => 86,
                570 => 76,
                560 => 54,
                480 => 82,
                470 => 72,
                460 => 48,
                _ => continue,
            };
            return Some(base + bonus);
        }
        if tok == "vega" {
            let model = tokens.get(idx + 1).and_then(|t| parse_leading_u32(t));
            return Some(match model {
                Some(64) => 122,
                Some(56) => 112,
                _ => 42,
            });
        }
        if tok == "arc" {
            let next = tokens.get(idx + 1).copied().unwrap_or("");
            if let Some(num) = next.strip_prefix('b').and_then(parse_leading_u32) {
                return Some(match num {
                    580 => 160,
                    570 => 142,
                    _ => 125,
                });
            }
            if let Some(num) = next.strip_prefix('a').and_then(parse_leading_u32) {
                return Some(match num {
                    770 => 145,
                    750 => 130,
                    580 => 108,
                    380 => 72,
                    _ => 80,
                });
            }
        }
    }
    if lower.contains("radeon") && (lower.contains("780m") || lower.contains("890m")) {
        return Some(82);
    }
    if lower.contains("iris xe") {
        return Some(44);
    }
    if lower.contains("uhd graphics") || lower.contains("hd graphics") {
        return Some(24);
    }
    None
}

pub fn score_cpu(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    for (idx, &tok) in tokens.iter().enumerate() {
        if tok == "ryzen" {
            let tier = tokens.get(idx + 1).and_then(|t| parse_leading_u32(t))?;
            let model = tokens
                .iter()
                .skip(idx + 2)
                .take(3)
                .find_map(|t| parse_leading_u32(t).filter(|&n| n >= 1000))?;
            let generation = model / 1000;
            let x3d = lower.contains("x3d");
            return Some(generation * 22 + tier * 10 + u32::from(x3d) * 35);
        }
        if matches!(tok, "i3" | "i5" | "i7" | "i9") {
            let tier = match tok {
                "i3" => 3,
                "i5" => 5,
                "i7" => 7,
                _ => 9,
            };
            let model = tokens
                .get(idx + 1)
                .and_then(|t| parse_leading_u32(t))?;
            let generation = if model >= 1000 {
                model / 1000
            } else {
                1
            };
            return Some(generation * 13 + tier * 10);
        }
        if tok == "ultra" {
            let tier = tokens.get(idx + 1).and_then(|t| parse_leading_u32(t)).unwrap_or(5);
            return Some(195 + tier * 10);
        }
        if tok == "fx" {
            let model = tokens.get(idx + 1).and_then(|t| parse_leading_u32(t)).unwrap_or(6300);
            return Some(if model >= 8000 { 52 } else { 42 });
        }
    }
    None
}

fn parse_leading_u32(token: &str) -> Option<u32> {
    let digits: String = token.chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty()).then(|| digits.parse().ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_great_playable_and_below_minimum_accurately() {
        let reqs = vec![Requirement {
            platform: "Windows".into(),
            minimum: "Processor: Intel Core i5-8400 or AMD Ryzen 3 3300X\nMemory: 12 GB RAM\nGraphics: NVIDIA GeForce GTX 1060 3GB or AMD Radeon RX 580 4GB".into(),
            recommended: "Processor: Intel Core i7-8700K or AMD Ryzen 5 3600X\nMemory: 16 GB RAM\nGraphics: NVIDIA GeForce GTX 1070 8GB or AMD Radeon RX Vega 56 8GB".into(),
        }];

        let strong = HostHardware {
            cpu: "AMD Ryzen 7 7800X3D".into(),
            gpu: Some("AMD Radeon RX 7900 XTX".into()),
            ram_gb: 32,
            vram_gb: Some(24),
            cpu_score: score_cpu("AMD Ryzen 7 7800X3D"),
            gpu_score: score_gpu("AMD Radeon RX 7900 XTX"),
        };
        assert_eq!(
            evaluate_fit_for(&strong, &reqs).unwrap().verdict,
            FitVerdict::Great
        );

        let mid = HostHardware {
            cpu: "Intel Core i5-8400".into(),
            gpu: Some("NVIDIA GeForce GTX 1060".into()),
            ram_gb: 12,
            vram_gb: Some(6),
            cpu_score: score_cpu("Intel Core i5-8400"),
            gpu_score: score_gpu("NVIDIA GeForce GTX 1060"),
        };
        assert_eq!(
            evaluate_fit_for(&mid, &reqs).unwrap().verdict,
            FitVerdict::Playable
        );

        let weak = HostHardware {
            cpu: "Intel Core i3-4130".into(),
            gpu: Some("Intel UHD Graphics 630".into()),
            ram_gb: 8,
            vram_gb: None,
            cpu_score: score_cpu("Intel Core i3-4130"),
            gpu_score: score_gpu("Intel UHD Graphics 630"),
        };
        assert_eq!(
            evaluate_fit_for(&weak, &reqs).unwrap().verdict,
            FitVerdict::BelowMinimum
        );
    }

    #[test]
    fn lspci_extractor_prefers_gpu_model_inside_brackets() {
        let line = "Advanced Micro Devices, Inc. [AMD/ATI] Navi 31 [Radeon RX 7900 XT/7900 XTX/7900M] (rev c8)";
        let extracted = extract_lspci_gpu(line);
        assert!(extracted.contains("7900"));
        assert!(score_gpu(&extracted).unwrap() >= 255);
    }
}
