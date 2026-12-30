//! What this computer can run, measured rather than assumed.
//!
//! Before anything is installed Koma reads the OS version, memory and, on Windows, the
//! NVIDIA driver through `nvidia-smi`. That only chooses which runtime to download.
//! Acceleration is claimed after the installed runtime multiplies matrices on the device
//! and gets the CPU's answer back.

use super::fault::Fault;
use super::manifest::{Accel, Manifest, Os, Profile, version_key};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gpu {
    pub name: String,
    pub driver: String,
    pub total: u64,
    pub free: u64,
    pub capability: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Machine {
    pub os: Option<Os>,
    pub arch: String,
    pub os_version: String,
    pub memory: u64,
    pub gpu: Option<Gpu>,
}

/// The device test's answer, from the installed runtime.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub backend: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub free: Option<u64>,
    #[serde(default)]
    pub capability: Option<String>,
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub bf16: bool,
    #[serde(default)]
    pub torch: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

impl Device {
    /// Accelerated only if the device computed correctly.
    pub fn accelerated(&self) -> bool {
        self.ok && matches!(self.backend.as_str(), "cuda" | "mps")
    }
}

/// Runs inside the installed interpreter; prints one JSON line.
pub const PROBE: &str = r#"
import json
out = {"backend": "cpu", "ok": False, "bf16": False}
try:
    import torch
    out["torch"] = torch.__version__
    if torch.cuda.is_available():
        device = torch.device("cuda")
        free, total = torch.cuda.mem_get_info()
        props = torch.cuda.get_device_properties(0)
        out.update(backend="cuda", name=props.name, capability=f"{props.major}.{props.minor}", total=int(total), free=int(free))
    elif getattr(torch.backends, "mps", None) is not None and torch.backends.mps.is_available():
        device = torch.device("mps")
        out.update(backend="mps", name="Apple GPU", total=int(torch.mps.recommended_max_memory()))
    else:
        device = torch.device("cpu")
    a = torch.randn(256, 256, generator=torch.Generator().manual_seed(0))
    b = torch.randn(256, 256, generator=torch.Generator().manual_seed(1))
    expected = a @ b
    got = (a.to(device) @ b.to(device)).cpu()
    out["ok"] = bool(torch.allclose(got, expected, atol=1e-2, rtol=1e-3))
    half = (a.to(device, torch.bfloat16) @ b.to(device, torch.bfloat16)).float().cpu()
    out["bf16"] = bool(((half - expected).abs().mean() < 0.5).item())
except Exception as error:
    out["error"] = f"{type(error).__name__}: {error}"[:300]
print(json.dumps(out))
"#;

pub fn parse_probe(stdout: &str) -> Option<Device> {
    stdout
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str(line.trim()).ok())
}

/// Parses `nvidia-smi --query-gpu=name,driver_version,memory.total,memory.free,compute_cap
/// --format=csv,noheader,nounits` (MiB) for the first GPU.
pub fn parse_nvidia_smi(text: &str) -> Option<Gpu> {
    let line = text.lines().find(|l| !l.trim().is_empty())?;
    let fields: Vec<&str> = line.split(',').map(str::trim).collect();
    let [name, driver, total, free, capability] = fields.as_slice() else {
        return None;
    };
    let mib = |s: &str| s.parse::<u64>().ok().map(|v| v * 1024 * 1024);
    Some(Gpu {
        name: (*name).to_owned(),
        driver: (*driver).to_owned(),
        total: mib(total)?,
        free: mib(free)?,
        capability: (*capability).to_owned(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub profile: String,
    /// Why a better profile wasn't chosen.
    pub note: Option<Fault>,
}

/// Picks the profile to install. `None` with a reason when nothing fits.
pub fn choose(manifest: &Manifest, machine: &Machine) -> Result<Choice, Fault> {
    let fits = |p: &&Profile| Some(p.os) == machine.os && p.arch == machine.arch;
    let mut candidates: Vec<&Profile> = manifest.profiles.iter().filter(fits).collect();
    if candidates.is_empty() {
        return Err(Fault::Unsupported);
    }
    candidates.sort_by_key(|p| match p.accel {
        Accel::Cuda | Accel::Mps => 0,
        Accel::Cpu => 1,
    });
    let mut note = None;
    for profile in candidates {
        if let Some(min) = &profile.min_os
            && version_key(&machine.os_version) < version_key(min)
        {
            note = Some(Fault::OsTooOld {
                needed: min.clone(),
            });
            continue;
        }
        if profile.accel == Accel::Cuda {
            let Some(gpu) = &machine.gpu else {
                note = Some(Fault::NoGpu);
                continue;
            };
            if let Some(min) = &profile.min_driver
                && version_key(&gpu.driver) < version_key(min)
            {
                note = Some(Fault::Driver {
                    found: gpu.driver.clone(),
                    needed: min.clone(),
                });
                continue;
            }
            if version_key(&gpu.capability) < version_key("7.5") {
                note = Some(Fault::GpuTooOld {
                    name: gpu.name.clone(),
                });
                continue;
            }
        }
        return Ok(Choice {
            profile: profile.id.clone(),
            note,
        });
    }
    Err(note.unwrap_or(Fault::Unsupported))
}

/// Why decensoring can't run on the probed device, or `None` when it can.
pub fn decensor_blocker(device: &Device, profile: &Profile) -> Option<Fault> {
    let settings = profile.decensor.as_ref()?;
    if device.error.is_some() {
        return Some(Fault::DeviceTest);
    }
    if !device.accelerated() {
        return Some(if device.backend == "cpu" {
            Fault::ProcessorOnly
        } else {
            Fault::DeviceTest
        });
    }
    let total = match device.backend.as_str() {
        "cuda" => device.total.unwrap_or(0),
        _ => device.total.unwrap_or(0).max(memory_total()),
    };
    if total < settings.min_memory {
        return Some(Fault::GraphicsMemory {
            available: total,
            needed: settings.min_memory,
        });
    }
    None
}

/// Free bytes on the volume holding `path`.
pub fn free_space(path: &Path) -> Option<u64> {
    let mut probe = path.to_path_buf();
    while !probe.exists() {
        probe = probe.parent()?.to_path_buf();
    }
    platform::free_space(&probe)
}

pub fn memory_total() -> u64 {
    platform::memory_total()
}

/// This computer as far as choosing a download goes.
pub fn machine() -> Machine {
    Machine {
        os: if cfg!(target_os = "macos") {
            Some(Os::Macos)
        } else if cfg!(windows) {
            Some(Os::Windows)
        } else {
            None
        },
        arch: std::env::consts::ARCH.to_owned(),
        os_version: platform::os_version(),
        memory: platform::memory_total(),
        gpu: platform::gpu(),
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::Gpu;
    use std::{ffi::CString, path::Path};

    fn sysctl_string(name: &str) -> Option<String> {
        let name = CString::new(name).ok()?;
        let mut size = 0usize;
        unsafe {
            if libc::sysctlbyname(
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut size,
                std::ptr::null_mut(),
                0,
            ) != 0
            {
                return None;
            }
            let mut buffer = vec![0u8; size];
            if libc::sysctlbyname(
                name.as_ptr(),
                buffer.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            ) != 0
            {
                return None;
            }
            buffer.truncate(size);
            while buffer.last() == Some(&0) {
                buffer.pop();
            }
            String::from_utf8(buffer).ok()
        }
    }

    pub fn os_version() -> String {
        sysctl_string("kern.osproductversion").unwrap_or_default()
    }

    pub fn memory_total() -> u64 {
        let name = CString::new("hw.memsize").expect("static name");
        let mut value = 0u64;
        let mut size = std::mem::size_of::<u64>();
        unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                (&mut value as *mut u64).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            );
        }
        value
    }

    pub fn gpu() -> Option<Gpu> {
        None
    }

    pub fn free_space(path: &Path) -> Option<u64> {
        use std::os::unix::ffi::OsStrExt;
        let path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(path.as_ptr(), &mut stats) } != 0 {
            return None;
        }
        Some(stats.f_bavail as u64 * stats.f_frsize)
    }
}

#[cfg(windows)]
mod platform {
    use super::{Gpu, parse_nvidia_smi};
    use std::{os::windows::ffi::OsStrExt, path::Path, process::Command};

    pub fn os_version() -> String {
        String::new()
    }

    pub fn memory_total() -> u64 {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
            return 0;
        }
        status.ullTotalPhys
    }

    pub fn gpu() -> Option<Gpu> {
        use std::os::windows::process::CommandExt;
        let root = std::env::var_os("SystemRoot")?;
        let program = Path::new(&root).join("System32").join("nvidia-smi.exe");
        if !program.is_file() {
            return None;
        }
        let output = Command::new(program)
            .args([
                "--query-gpu=name,driver_version,memory.total,memory.free,compute_cap",
                "--format=csv,noheader,nounits",
            ])
            .creation_flags(0x0800_0000)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        parse_nvidia_smi(&String::from_utf8_lossy(&output.stdout))
    }

    pub fn free_space(path: &Path) -> Option<u64> {
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut available = 0u64;
        if unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut available,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
        {
            return None;
        }
        Some(available)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use super::Gpu;
    use std::path::Path;
    pub fn os_version() -> String {
        String::new()
    }
    pub fn memory_total() -> u64 {
        0
    }
    pub fn gpu() -> Option<Gpu> {
        None
    }
    pub fn free_space(_path: &Path) -> Option<u64> {
        None
    }
}
