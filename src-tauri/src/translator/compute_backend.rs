use serde::Serialize;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND,
};

use super::runtime::CREATE_NO_WINDOW;

/// A discrete GPU needs at least this much dedicated memory to be worth offloading to.
pub const MIN_GPU_DEDICATED_VRAM_MIB: u64 = 2048;
const DEVICE_LIST_TIMEOUT_MS: u64 = 15_000;
const DEVICE_LIST_POLL_MS: u64 = 50;
const DEVICE_LIST_TIMED_OUT: &str = "timed out";
const DEVICE_LIST_FAILED: &str = "the AI engine could not list GPUs";
const BYTES_PER_MIB: usize = 1024 * 1024;
const VULKAN_DEVICE_PREFIX: &str = "Vulkan";
const GPU_OUT_OF_MEMORY_MARKERS: [&str; 4] = [
    "out of memory",
    "outofdevicememory",
    "failed to allocate",
    "unable to allocate",
];
/// Vulkan API failures. Plain "vulkan" is not a marker: every GPU launch log names it.
const GPU_DRIVER_ERROR_MARKERS: [&str; 3] =
    ["vk::", "errordevicelost", "errorinitializationfailed"];

/// A device reported by `llama-server --list-devices`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VulkanDevice {
    /// The value llama-server accepts for `-dev`, such as `Vulkan1`.
    pub id: String,
    pub name: String,
    pub total_mib: u64,
}

/// A hardware adapter reported by DXGI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuAdapter {
    pub name: String,
    pub dedicated_video_memory_mib: u64,
}

/// Where llama-server runs the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComputeDevice {
    Gpu {
        device_id: String,
        device_name: String,
    },
    Cpu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputeBackendKind {
    Gpu,
    Cpu,
}

/// The compute backend of the running local runtime, as reported to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComputeBackendStatus {
    pub kind: ComputeBackendKind,
    pub device_name: Option<String>,
    /// Set only when the runtime runs on the CPU because a GPU launch failed or GPU
    /// detection failed; `None` on the CPU means no suitable GPU was found.
    pub fallback_reason: Option<String>,
}

impl ComputeBackendStatus {
    pub fn for_device(device: &ComputeDevice) -> Self {
        match device {
            ComputeDevice::Gpu { device_name, .. } => Self {
                kind: ComputeBackendKind::Gpu,
                device_name: Some(device_name.clone()),
                fallback_reason: None,
            },
            ComputeDevice::Cpu => Self {
                kind: ComputeBackendKind::Cpu,
                device_name: None,
                fallback_reason: None,
            },
        }
    }

    pub fn cpu_fallback(reason: String) -> Self {
        Self {
            kind: ComputeBackendKind::Cpu,
            device_name: None,
            fallback_reason: Some(reason),
        }
    }
}

/// Picks the GPU llama-server should offload to, or the CPU when no discrete GPU has
/// enough dedicated memory. `Err` is a short plain-English reason when the devices
/// could not be listed; the runtime then runs on the CPU and reports that reason.
pub fn detect_compute_device(server_path: &Path) -> Result<ComputeDevice, String> {
    let devices = list_vulkan_devices(server_path).map_err(|(cause, detail)| {
        eprintln!("GPU detection failed; the local runtime will use the CPU: {detail}");
        format!("GPU detection failed: {cause}")
    })?;
    let adapters = query_dxgi_adapters()
        .map_err(|error| eprintln!("DXGI adapter query failed; using GPU names only: {error}"))
        .ok();
    Ok(select_compute_device(&devices, adapters.as_deref()))
}

/// Parses the lines `  VulkanN: <name> (<total> MiB, <free> MiB free)` and skips
/// everything else.
pub fn parse_list_devices_output(output: &str) -> Vec<VulkanDevice> {
    output
        .lines()
        .filter_map(parse_vulkan_device_line)
        .collect()
}

fn parse_vulkan_device_line(line: &str) -> Option<VulkanDevice> {
    let (id, rest) = line.trim().split_once(": ")?;
    let index = id.strip_prefix(VULKAN_DEVICE_PREFIX)?;
    if index.is_empty() || !index.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let (name, memory) = rest.rsplit_once(" (")?;
    let (total, free) = memory.strip_suffix(" MiB free)")?.split_once(" MiB, ")?;
    free.parse::<u64>().ok()?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    Some(VulkanDevice {
        id: id.to_string(),
        name: name.to_string(),
        total_mib: total.parse().ok()?,
    })
}

/// Integrated GPU names. Such a device is never selected, even when DXGI reports a large
/// dedicated memory for it: AMD APUs report their shared-memory carve-out there.
pub fn is_integrated_gpu_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let intel_integrated = name.contains("intel")
        && ["uhd", "hd graphics", "iris"]
            .iter()
            .any(|marker| name.contains(marker));
    let amd_integrated = (name.contains("amd") || name.contains("radeon"))
        && (name.contains("radeon(tm) graphics") || name.contains("vega"));
    intel_integrated || amd_integrated
}

/// Selects the discrete GPU with the most dedicated memory. Integrated GPU names are
/// skipped; DXGI adapter info, matched by name, gives dedicated memory, and a device
/// DXGI does not describe uses its Vulkan memory size.
pub fn select_compute_device(
    devices: &[VulkanDevice],
    dxgi_adapters: Option<&[GpuAdapter]>,
) -> ComputeDevice {
    devices
        .iter()
        .filter_map(|device| {
            discrete_gpu_memory_mib(device, dxgi_adapters).map(|memory_mib| (device, memory_mib))
        })
        .filter(|(_, memory_mib)| *memory_mib >= MIN_GPU_DEDICATED_VRAM_MIB)
        .max_by_key(|(_, memory_mib)| *memory_mib)
        .map(|(device, _)| ComputeDevice::Gpu {
            device_id: device.id.clone(),
            device_name: device.name.clone(),
        })
        .unwrap_or(ComputeDevice::Cpu)
}

fn discrete_gpu_memory_mib(
    device: &VulkanDevice,
    dxgi_adapters: Option<&[GpuAdapter]>,
) -> Option<u64> {
    if is_integrated_gpu_name(&device.name) {
        return None;
    }
    let dxgi_adapter = dxgi_adapters.and_then(|adapters| {
        adapters
            .iter()
            .find(|adapter| adapter.name.trim().eq_ignore_ascii_case(&device.name))
    });
    Some(dxgi_adapter.map_or(device.total_mib, |adapter| {
        adapter.dedicated_video_memory_mib
    }))
}

/// Short plain-English cause of a failed GPU launch for the runtime status.
pub fn gpu_start_failure_reason(error: &str) -> String {
    let error = error.to_ascii_lowercase();
    let cause = if GPU_OUT_OF_MEMORY_MARKERS
        .iter()
        .any(|marker| error.contains(marker))
    {
        "out of memory"
    } else if error.contains("failed to become ready within") {
        "timed out while loading the model"
    } else if GPU_DRIVER_ERROR_MARKERS
        .iter()
        .any(|marker| error.contains(marker))
    {
        "GPU driver error"
    } else {
        "the AI engine stopped during GPU startup"
    };
    format!("GPU start failed: {cause}")
}

/// Runs `llama-server --list-devices`. `Err` holds a short cause for the runtime status
/// and the detail for the log.
fn list_vulkan_devices(server_path: &Path) -> Result<Vec<VulkanDevice>, (&'static str, String)> {
    let failed = |detail: String| (DEVICE_LIST_FAILED, detail);
    let mut child = Command::new(server_path)
        .arg("--list-devices")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| {
            failed(format!(
                "Failed to run llama-server --list-devices: {error}"
            ))
        })?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| failed("llama-server --list-devices output is unavailable".to_string()))?;
    let reader = std::thread::spawn(move || {
        let mut output = Vec::new();
        stdout.read_to_end(&mut output).map(|_| output)
    });

    let deadline = Instant::now() + Duration::from_millis(DEVICE_LIST_TIMEOUT_MS);
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| {
            failed(format!(
                "Failed to wait for llama-server --list-devices: {error}"
            ))
        })? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err((
                DEVICE_LIST_TIMED_OUT,
                format!(
                    "llama-server --list-devices did not finish within {} seconds",
                    DEVICE_LIST_TIMEOUT_MS / 1000
                ),
            ));
        }
        std::thread::sleep(Duration::from_millis(DEVICE_LIST_POLL_MS));
    };
    let output = reader
        .join()
        .map_err(|_| failed("llama-server --list-devices output reader panicked".to_string()))?
        .map_err(|error| {
            failed(format!(
                "Failed to read llama-server --list-devices output: {error}"
            ))
        })?;
    if !status.success() {
        return Err(failed(format!(
            "llama-server --list-devices exited with {status}"
        )));
    }
    Ok(parse_list_devices_output(&String::from_utf8_lossy(&output)))
}

fn query_dxgi_adapters() -> Result<Vec<GpuAdapter>, String> {
    // SAFETY: DXGI factory and adapter calls on COM objects owned by this function.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }
        .map_err(|error| format!("CreateDXGIFactory1 failed: {error}"))?;
    let mut adapters = Vec::new();
    for index in 0u32.. {
        let adapter = match unsafe { factory.EnumAdapters1(index) } {
            Ok(adapter) => adapter,
            Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(error) => return Err(format!("EnumAdapters1({index}) failed: {error}")),
        };
        let desc = unsafe { adapter.GetDesc1() }
            .map_err(|error| format!("GetDesc1 for adapter {index} failed: {error}"))?;
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let name_len = desc
            .Description
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(desc.Description.len());
        adapters.push(GpuAdapter {
            name: String::from_utf16_lossy(&desc.Description[..name_len]),
            dedicated_video_memory_mib: (desc.DedicatedVideoMemory / BYTES_PER_MIB) as u64,
        });
    }
    Ok(adapters)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEV_MACHINE_LIST_DEVICES: &str = "Available devices:\r\n  Vulkan0: Intel(R) UHD Graphics (3946 MiB, 3551 MiB free)\r\n  Vulkan1: NVIDIA GeForce GTX 1650 with Max-Q Design (4152 MiB, 3553 MiB free)\r\n";

    fn adapter(name: &str, dedicated_video_memory_mib: u64) -> GpuAdapter {
        GpuAdapter {
            name: name.to_string(),
            dedicated_video_memory_mib,
        }
    }

    #[test]
    fn parses_list_devices_output_from_dev_machine() {
        let devices = parse_list_devices_output(DEV_MACHINE_LIST_DEVICES);

        assert_eq!(
            devices,
            vec![
                VulkanDevice {
                    id: "Vulkan0".to_string(),
                    name: "Intel(R) UHD Graphics".to_string(),
                    total_mib: 3946,
                },
                VulkanDevice {
                    id: "Vulkan1".to_string(),
                    name: "NVIDIA GeForce GTX 1650 with Max-Q Design".to_string(),
                    total_mib: 4152,
                },
            ]
        );
    }

    #[test]
    fn dev_machine_selects_discrete_nvidia_gpu_with_and_without_dxgi() {
        let devices = parse_list_devices_output(DEV_MACHINE_LIST_DEVICES);
        let expected = ComputeDevice::Gpu {
            device_id: "Vulkan1".to_string(),
            device_name: "NVIDIA GeForce GTX 1650 with Max-Q Design".to_string(),
        };
        let dxgi = [
            adapter("Intel(R) UHD Graphics", 128),
            adapter("NVIDIA GeForce GTX 1650 with Max-Q Design", 3962),
        ];

        assert_eq!(select_compute_device(&devices, Some(&dxgi)), expected);
        assert_eq!(select_compute_device(&devices, None), expected);
    }

    #[test]
    fn single_integrated_gpu_selects_cpu() {
        let devices =
            parse_list_devices_output("  Vulkan0: Intel(R) UHD Graphics (7972 MiB, 7000 MiB free)");

        assert_eq!(select_compute_device(&devices, None), ComputeDevice::Cpu);
        assert_eq!(
            select_compute_device(&devices, Some(&[adapter("Intel(R) UHD Graphics", 128)])),
            ComputeDevice::Cpu
        );
    }

    #[test]
    fn no_devices_selects_cpu() {
        assert!(parse_list_devices_output("Available devices:\n").is_empty());
        assert_eq!(select_compute_device(&[], None), ComputeDevice::Cpu);
    }

    #[test]
    fn malformed_device_lines_are_skipped() {
        let output = "\
  Vulkan: Missing Index (4096 MiB, 4000 MiB free)
  VulkanX: Bad Index (4096 MiB, 4000 MiB free)
  CUDA0: Other Backend (4096 MiB, 4000 MiB free)
  Vulkan2: No Memory Info
  Vulkan3: Bad Numbers (lots MiB, 4000 MiB free)
  Vulkan4:  (4096 MiB, 4000 MiB free)
  Vulkan5: AMD Radeon RX 6600 (8176 MiB, 7900 MiB free)";

        let devices = parse_list_devices_output(output);

        assert_eq!(
            devices,
            vec![VulkanDevice {
                id: "Vulkan5".to_string(),
                name: "AMD Radeon RX 6600".to_string(),
                total_mib: 8176,
            }]
        );
    }

    #[test]
    fn dxgi_dedicated_memory_below_minimum_selects_cpu() {
        let devices = parse_list_devices_output(
            "  Vulkan0: NVIDIA GeForce GT 1030 (2048 MiB, 1900 MiB free)",
        );

        assert_eq!(
            select_compute_device(&devices, Some(&[adapter("NVIDIA GeForce GT 1030", 1990)])),
            ComputeDevice::Cpu
        );
    }

    #[test]
    fn selects_discrete_gpu_with_most_dedicated_memory() {
        let devices = parse_list_devices_output(
            "  Vulkan0: NVIDIA GeForce RTX 3060 (12288 MiB, 11000 MiB free)\n  Vulkan1: NVIDIA GeForce RTX 4060 (8188 MiB, 7900 MiB free)",
        );

        assert_eq!(
            select_compute_device(&devices, None),
            ComputeDevice::Gpu {
                device_id: "Vulkan0".to_string(),
                device_name: "NVIDIA GeForce RTX 3060".to_string(),
            }
        );
    }

    #[test]
    fn apu_with_large_dxgi_memory_never_beats_the_discrete_gpu() {
        let devices = parse_list_devices_output(
            "  Vulkan0: AMD Radeon(TM) Graphics (8192 MiB, 7900 MiB free)\n  Vulkan1: NVIDIA GeForce RTX 3050 Laptop GPU (4096 MiB, 3900 MiB free)",
        );
        let dxgi = [
            adapter("AMD Radeon(TM) Graphics", 8192),
            adapter("NVIDIA GeForce RTX 3050 Laptop GPU", 4096),
        ];

        assert_eq!(
            select_compute_device(&devices, Some(&dxgi)),
            ComputeDevice::Gpu {
                device_id: "Vulkan1".to_string(),
                device_name: "NVIDIA GeForce RTX 3050 Laptop GPU".to_string(),
            }
        );
        assert_eq!(
            select_compute_device(&devices[..1], Some(&dxgi[..1])),
            ComputeDevice::Cpu
        );
    }

    #[test]
    fn device_listing_failure_is_reported_as_a_detection_failure() {
        let missing_server = std::env::temp_dir()
            .join(format!("kotone_missing_engine_{}", std::process::id()))
            .join("llama-server.exe");

        assert_eq!(
            detect_compute_device(&missing_server),
            Err("GPU detection failed: the AI engine could not list GPUs".to_string())
        );
    }

    /// Checks the real `llama-server --list-devices` output and DXGI adapters of this
    /// machine: set KOTONE_LLAMA_SERVER_EXE to a Vulkan llama-server.exe and run
    /// `cargo test real_llama_server -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs KOTONE_LLAMA_SERVER_EXE and a machine with a discrete GPU"]
    fn real_llama_server_device_detection_selects_a_discrete_gpu() {
        let server_path =
            std::env::var_os("KOTONE_LLAMA_SERVER_EXE").expect("set KOTONE_LLAMA_SERVER_EXE");
        let server_path = Path::new(&server_path);

        let devices = list_vulkan_devices(server_path).expect("list devices");
        let adapters = query_dxgi_adapters().expect("query DXGI adapters");
        let selected = detect_compute_device(server_path).expect("detect compute device");
        println!("devices: {devices:?}\nDXGI adapters: {adapters:?}\nselected: {selected:?}");

        let ComputeDevice::Gpu { device_name, .. } = &selected else {
            panic!("no discrete GPU selected: {selected:?}");
        };
        assert!(!is_integrated_gpu_name(device_name), "{device_name}");
        assert_eq!(selected, select_compute_device(&devices, Some(&adapters)));
    }

    #[test]
    fn integrated_gpu_name_heuristic() {
        for name in [
            "Intel(R) UHD Graphics",
            "Intel(R) HD Graphics 620",
            "Intel(R) Iris(R) Xe Graphics",
            "AMD Radeon(TM) Graphics",
            "AMD Radeon(TM) Vega 8 Graphics",
        ] {
            assert!(is_integrated_gpu_name(name), "{name}");
        }
        for name in [
            "NVIDIA GeForce GTX 1650 with Max-Q Design",
            "AMD Radeon RX 6600",
            "Intel(R) Arc(TM) A770 Graphics",
        ] {
            assert!(!is_integrated_gpu_name(name), "{name}");
        }
    }

    #[test]
    fn gpu_start_failure_reason_names_plain_causes() {
        assert_eq!(
            gpu_start_failure_reason(
                "llama-server exited before it became ready (exit code 1) [LLAMA_SERVER_EXITED]\nggml_vulkan: Device memory allocation of size 2147483648 failed.\nvk::Device::allocateMemory: ErrorOutOfDeviceMemory"
            ),
            "GPU start failed: out of memory"
        );
        assert_eq!(
            gpu_start_failure_reason(
                "llama-server on port 11435 failed to become ready within 120 seconds"
            ),
            "GPU start failed: timed out while loading the model"
        );
        assert_eq!(
            gpu_start_failure_reason(
                "ggml_vulkan: vk::PhysicalDevice::createDevice: ErrorDeviceLost"
            ),
            "GPU start failed: GPU driver error"
        );
        assert_eq!(
            gpu_start_failure_reason(
                "llama-server exited before it became ready (exit code 1)\nload_backend: loaded Vulkan backend\nerror while handling argument \"-dev\": invalid device: Vulkan9"
            ),
            "GPU start failed: the AI engine stopped during GPU startup"
        );
    }

    #[test]
    fn compute_backend_status_serializes_contract_fields() {
        let gpu = ComputeBackendStatus::for_device(&ComputeDevice::Gpu {
            device_id: "Vulkan1".to_string(),
            device_name: "NVIDIA GeForce GTX 1650 with Max-Q Design".to_string(),
        });
        let fallback =
            ComputeBackendStatus::cpu_fallback("GPU start failed: out of memory".to_string());

        assert_eq!(
            serde_json::to_value(&gpu).expect("serialize gpu"),
            serde_json::json!({
                "kind": "gpu",
                "device_name": "NVIDIA GeForce GTX 1650 with Max-Q Design",
                "fallback_reason": null
            })
        );
        assert_eq!(
            serde_json::to_value(&fallback).expect("serialize fallback"),
            serde_json::json!({
                "kind": "cpu",
                "device_name": null,
                "fallback_reason": "GPU start failed: out of memory"
            })
        );
        assert_eq!(
            ComputeBackendStatus::for_device(&ComputeDevice::Cpu).fallback_reason,
            None
        );
    }
}
