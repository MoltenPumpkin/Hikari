//! GPUs from `/sys/class/drm`, Vulkan drivers, and the speech-to-text plan
//! that follows from the available compute.

use crate::host::Host;
use crate::libs;
use hikari_core::profile::{CpuInfo, Gpu, GpuVendor, MemoryInfo, SpeechPlan, SttBackend, WhisperModel};

const GIB: u64 = 1 << 30;

const ICD_DIRS: &[&str] = &[
    "/usr/share/vulkan/icd.d",
    "/etc/vulkan/icd.d",
    "/usr/local/share/vulkan/icd.d",
    "/run/opengl-driver/share/vulkan/icd.d",
];

const PCI_IDS: &[&str] = &["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids", "/usr/share/pci.ids"];

/// AMD integrated GPU code names as they appear in `pci.ids`.
const AMD_APU_NAMES: &[&str] = &[
    "Renoir",
    "Cezanne",
    "Lucienne",
    "Barcelo",
    "Rembrandt",
    "Phoenix",
    "Hawk Point",
    "Raphael",
    "Granite Ridge",
    "Strix",
    "Krackan",
    "Mendocino",
    "Picasso",
    "Raven",
    "Van Gogh",
    "Dragon Range",
];

pub fn detect_gpus(host: &Host) -> Vec<Gpu> {
    let icds: Vec<String> = ICD_DIRS.iter().flat_map(|d| host.list(d)).map(|f| f.to_ascii_lowercase()).collect();
    let smi = nvidia_smi_memory(host);

    host.list("/sys/class/drm")
        .into_iter()
        .filter(|n| n.strip_prefix("card").is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit())))
        .filter_map(|card| {
            let dev = format!("/sys/class/drm/{card}/device");
            let vendor_id = hex_id(&host.read_trim(format!("{dev}/vendor"))?)?;
            let device_id = hex_id(&host.read_trim(format!("{dev}/device")).unwrap_or_default()).unwrap_or(0);
            let vendor = match vendor_id {
                0x10de => GpuVendor::Nvidia,
                0x1002 => GpuVendor::Amd,
                0x8086 => GpuVendor::Intel,
                other => GpuVendor::Other(format!("{other:04x}")),
            };
            let driver = host.link_name(format!("{dev}/driver")).unwrap_or_default();
            let name = pci_name(host, vendor_id, device_id);
            let pci_addr = host.link_target(&dev).and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()));

            let vram_bytes = match vendor {
                GpuVendor::Amd => host.read_u64(format!("{dev}/mem_info_vram_total")),
                GpuVendor::Nvidia => pci_addr
                    .as_ref()
                    .and_then(|a| smi.iter().find(|(bus, _)| bus.ends_with(&a.to_ascii_lowercase())).map(|(_, b)| *b)),
                _ => None,
            };
            let integrated = match vendor {
                // Arc discrete parts: Alchemist 0x56xx, Battlemage 0xe20x.
                GpuVendor::Intel => !(device_id >> 8 == 0x56 || device_id >> 4 == 0xe20),
                GpuVendor::Amd => {
                    vram_bytes.is_some_and(|v| v < 3 * GIB)
                        || name.as_deref().is_some_and(|n| AMD_APU_NAMES.iter().any(|a| n.contains(a)))
                }
                _ => false,
            };
            let icd_keys: &[&str] = match vendor {
                GpuVendor::Intel => &["intel"],
                GpuVendor::Amd => &["radeon", "amd"],
                GpuVendor::Nvidia => &["nvidia", "nouveau"],
                GpuVendor::Other(_) => &[],
            };
            let vulkan = icds.iter().any(|f| icd_keys.iter().any(|k| f.contains(k)));
            Some(Gpu {
                card,
                pci_id: format!("{vendor_id:04x}:{device_id:04x}"),
                vendor,
                name,
                driver,
                primary: host.read_trim(format!("{dev}/boot_vga")).as_deref() == Some("1"),
                integrated,
                vram_bytes: if integrated { None } else { vram_bytes },
                vulkan,
            })
        })
        .collect()
}

fn hex_id(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok()
}

/// `(pci bus id, total memory)` for each NVIDIA GPU, from `nvidia-smi`.
fn nvidia_smi_memory(host: &Host) -> Vec<(String, u64)> {
    let Some(out) = host.run("nvidia-smi", &["--query-gpu=pci.bus_id,memory.total", "--format=csv,noheader,nounits"])
    else {
        return Vec::new();
    };
    out.lines()
        .filter_map(|l| {
            let (bus, mib) = l.split_once(',')?;
            Some((bus.trim().to_ascii_lowercase(), mib.trim().parse::<u64>().ok()? << 20))
        })
        .collect()
}

/// Look up a device's marketing name in the system's `pci.ids`.
fn pci_name(host: &Host, vendor: u32, device: u32) -> Option<String> {
    let text = PCI_IDS.iter().find_map(|p| host.read(p))?;
    let vendor_hex = format!("{vendor:04x}");
    let device_hex = format!("{device:04x}");
    let mut in_vendor = false;
    for line in text.lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if !line.starts_with('\t') {
            if in_vendor {
                break;
            }
            in_vendor = line.starts_with(&vendor_hex);
        } else if in_vendor && !line.starts_with("\t\t") {
            let rest = &line[1..];
            if let Some(name) = rest.strip_prefix(&device_hex) {
                return Some(name.trim().to_string());
            }
        }
    }
    None
}

/// Pick the speech-to-text backend and Whisper model for this machine.
///
/// The goal is to transcribe a typical spoken command (about five seconds of
/// audio) in under ~1.5 s. These are starting estimates; the voice pipeline
/// benchmarks the real latency on first use and adjusts.
pub fn plan_speech(host: &Host, gpus: &[Gpu], cpu: &CpuInfo, mem: &MemoryInfo, language: &str) -> SpeechPlan {
    let english_only = language.to_ascii_lowercase().starts_with("en");
    let threads = cpu.physical_cores.clamp(1, 8);
    let cuda = libs::available(host, "libcuda.so.1");
    let rocm = libs::available(host, "libamdhip64.so")
        || libs::available(host, "libamdhip64.so.6")
        || host.exists("/opt/rocm");
    let vulkan_loader = libs::available(host, "libvulkan.so.1");

    let describe = |g: &Gpu| g.name.clone().unwrap_or_else(|| format!("{} GPU", g.vendor));
    let vram = |g: &Gpu| g.vram_bytes.unwrap_or(0);

    // Prefer discrete GPUs, then the largest VRAM.
    let mut order: Vec<usize> = (0..gpus.len()).collect();
    order.sort_by_key(|&i| (gpus[i].integrated, std::cmp::Reverse(vram(&gpus[i]))));

    let mut plan = None;
    for &i in &order {
        let g = &gpus[i];
        let (backend, model) = match g.vendor {
            GpuVendor::Nvidia if g.driver == "nvidia" && cuda => (
                SttBackend::Cuda,
                if vram(g) >= 6 * GIB {
                    WhisperModel::LargeV3Turbo
                } else if vram(g) >= 3 * GIB {
                    WhisperModel::Small
                } else {
                    WhisperModel::Base
                },
            ),
            GpuVendor::Amd if !g.integrated && rocm => (
                SttBackend::Rocm,
                if vram(g) >= 8 * GIB {
                    WhisperModel::LargeV3Turbo
                } else if vram(g) >= 4 * GIB {
                    WhisperModel::Small
                } else {
                    WhisperModel::Base
                },
            ),
            _ if g.vulkan && vulkan_loader => (
                SttBackend::Vulkan,
                if g.integrated {
                    WhisperModel::Base
                } else if vram(g) >= 8 * GIB {
                    WhisperModel::LargeV3Turbo
                } else if vram(g) >= 4 * GIB {
                    WhisperModel::Small
                } else {
                    WhisperModel::Base
                },
            ),
            _ => continue,
        };
        let kind = if g.integrated { "integrated" } else { "discrete" };
        plan = Some(SpeechPlan {
            reason: format!(
                "{backend} on {} ({kind}); {model} should keep a 5-second command under ~1.5 s",
                describe(g)
            ),
            backend,
            gpu: Some(i),
            model,
            english_only,
            threads,
        });
        break;
    }

    plan.unwrap_or_else(|| {
        let model = if mem.total_bytes > 0 && mem.total_bytes < 4 * GIB {
            WhisperModel::Tiny
        } else if cpu.has("avx2") || cpu.has("neon") {
            if cpu.physical_cores >= 4 { WhisperModel::Base } else { WhisperModel::Tiny }
        } else {
            WhisperModel::Tiny
        };
        let why = if gpus.is_empty() { "no GPU found" } else { "no usable GPU compute driver" };
        SpeechPlan {
            reason: format!("CPU with {threads} threads ({why}); {model} should keep a 5-second command under ~1.5 s"),
            backend: SttBackend::Cpu,
            gpu: None,
            model,
            english_only,
            threads,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fixture::Fixture;

    const PCI_IDS_SAMPLE: &str = "# comment\n1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t15bf  Phoenix1\n\t744c  Navi 31 [Radeon RX 7900 XT/7900 XTX]\n\t\t1002 0e3b  Subsystem\n10de  NVIDIA Corporation\n\t2684  AD102 [GeForce RTX 4090]\n";

    fn amd_apu() -> Fixture {
        Fixture::new()
            .file("usr/share/hwdata/pci.ids", PCI_IDS_SAMPLE)
            .file("sys/class/drm/card1/device/vendor", "0x1002")
            .file("sys/class/drm/card1/device/device", "0x15bf")
            .file("sys/class/drm/card1/device/boot_vga", "1")
            .file("sys/class/drm/card1/device/mem_info_vram_total", "536870912")
            .symlink("sys/class/drm/card1/device/driver", "../../../bus/pci/drivers/amdgpu")
            .dir("sys/class/drm/card1-eDP-1")
            .dir("sys/class/drm/renderD128")
            .file("usr/share/vulkan/icd.d/radeon_icd.x86_64.json", "{}")
            .file("usr/lib/x86_64-linux-gnu/libvulkan.so.1", "")
    }

    #[test]
    fn amd_apu_detected_as_integrated_with_vulkan() {
        let fx = amd_apu();
        let gpus = detect_gpus(&fx.host(&[]));
        assert_eq!(gpus.len(), 1);
        let g = &gpus[0];
        assert_eq!(g.vendor, GpuVendor::Amd);
        assert_eq!(g.name.as_deref(), Some("Phoenix1"));
        assert_eq!(g.driver, "amdgpu");
        assert!(g.primary && g.integrated && g.vulkan);
        assert_eq!(g.vram_bytes, None);
    }

    #[test]
    fn apu_plans_vulkan_base() {
        let fx = amd_apu();
        let host = fx.host(&[]);
        let gpus = detect_gpus(&host);
        let cpu = CpuInfo { physical_cores: 8, features: vec!["avx2".into()], ..Default::default() };
        let plan = plan_speech(&host, &gpus, &cpu, &MemoryInfo { total_bytes: 32 * GIB, swap_bytes: 0 }, "en-US");
        assert_eq!(plan.backend, SttBackend::Vulkan);
        assert_eq!(plan.model, WhisperModel::Base);
        assert!(plan.english_only);
        assert_eq!(plan.model_file(), "ggml-base.en.bin");
    }

    #[test]
    fn nvidia_with_cuda_prefers_large_model() {
        let fx = Fixture::new()
            .file("usr/share/hwdata/pci.ids", PCI_IDS_SAMPLE)
            .symlink("sys/class/drm/card0/device", "../../../devices/pci0000:00/0000:01:00.0")
            .file("sys/devices/pci0000:00/0000:01:00.0/vendor", "0x10de")
            .file("sys/devices/pci0000:00/0000:01:00.0/device", "0x2684")
            .symlink("sys/devices/pci0000:00/0000:01:00.0/driver", "../../../bus/pci/drivers/nvidia")
            .file("usr/lib/libcuda.so.1", "")
            .bin("nvidia-smi");
        let runner = crate::host::FakeRunner::default().with(
            "nvidia-smi --query-gpu=pci.bus_id,memory.total --format=csv,noheader,nounits",
            "00000000:01:00.0, 24564\n",
        );
        let host = fx.host_with(&[], runner);
        let gpus = detect_gpus(&host);
        assert_eq!(gpus[0].name.as_deref(), Some("AD102 [GeForce RTX 4090]"));
        assert_eq!(gpus[0].vram_bytes, Some(24564 << 20));
        let plan = plan_speech(&host, &gpus, &CpuInfo::default(), &MemoryInfo::default(), "de-DE");
        assert_eq!(
            (plan.backend, plan.model, plan.english_only),
            (SttBackend::Cuda, WhisperModel::LargeV3Turbo, false)
        );
    }

    #[test]
    fn cpu_fallbacks() {
        let fx = Fixture::new();
        let host = fx.host(&[]);
        let strong = CpuInfo { physical_cores: 8, features: vec!["avx2".into()], ..Default::default() };
        let plan = plan_speech(&host, &[], &strong, &MemoryInfo { total_bytes: 16 * GIB, swap_bytes: 0 }, "en");
        assert_eq!((plan.backend, plan.model, plan.threads), (SttBackend::Cpu, WhisperModel::Base, 8));
        let weak = CpuInfo { physical_cores: 2, ..Default::default() };
        let plan = plan_speech(&host, &[], &weak, &MemoryInfo::default(), "en");
        assert_eq!(plan.model, WhisperModel::Tiny);
    }
}
