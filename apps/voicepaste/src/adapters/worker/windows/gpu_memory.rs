//! Read-only NVIDIA telemetry. No CUDA context, model allocation or downloads.
use super::super::startup::MemoryBudget;
use std::{ffi::c_void, mem::transmute, ptr::null_mut};
use voicepaste_core::settings::Settings;
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
};

type Status = u32;
type Device = *mut c_void;
type Init = unsafe extern "C" fn() -> Status;
type Shutdown = unsafe extern "C" fn() -> Status;
type Count = unsafe extern "C" fn(*mut u32) -> Status;
type Handle = unsafe extern "C" fn(u32, *mut Device) -> Status;
type MemoryInfo = unsafe extern "C" fn(Device, *mut Memory) -> Status;

#[repr(C)]
#[derive(Default)]
struct Memory {
    total: u64,
    free: u64,
    used: u64,
}

struct Library(HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: this owner holds one successful LoadLibraryExW reference.
        unsafe {
            FreeLibrary(self.0);
        }
    }
}
struct Session(Shutdown);
impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: successful NVML initialization, and Library outlives Session.
        unsafe {
            (self.0)();
        }
    }
}

fn checked(status: Status) -> Result<(), String> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("NVIDIA memory query failed ({status})"))
    }
}

pub(super) fn budget(settings: &Settings) -> Result<MemoryBudget, String> {
    // NVML ordinals need not match CUDA ordinals. Only make a decision when
    // there is one NVIDIA device and no caller-provided CUDA device remapping.
    if std::env::var_os("CUDA_VISIBLE_DEVICES").is_some() {
        return Err("VRAM preflight unavailable with CUDA_VISIBLE_DEVICES override".into());
    }
    let required = required_bytes(settings)?;
    let name: Vec<u16> = "nvml.dll\0".encode_utf16().collect();
    // SAFETY: trusted system-directory DLL only, no application/PATH search.
    let module = unsafe { LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module.is_null() {
        return Err("NVIDIA memory telemetry is unavailable".into());
    }
    let library = Library(module);
    // SAFETY: signatures match NVIDIA's NVML C ABI. Symbols are checked before
    // calls, handles stay local, and all calls finish before the DLL is unloaded.
    unsafe {
        let init: Init = transmute(
            GetProcAddress(library.0, c"nvmlInit_v2".as_ptr().cast())
                .ok_or("Missing NVML initialization")?,
        );
        let shutdown: Shutdown = transmute(
            GetProcAddress(library.0, c"nvmlShutdown".as_ptr().cast())
                .ok_or("Missing NVML shutdown")?,
        );
        let count: Count = transmute(
            GetProcAddress(library.0, c"nvmlDeviceGetCount_v2".as_ptr().cast())
                .ok_or("Missing NVML device count")?,
        );
        let handle: Handle = transmute(
            GetProcAddress(library.0, c"nvmlDeviceGetHandleByIndex_v2".as_ptr().cast())
                .ok_or("Missing NVML device lookup")?,
        );
        let info: MemoryInfo = transmute(
            GetProcAddress(library.0, c"nvmlDeviceGetMemoryInfo".as_ptr().cast())
                .ok_or("Missing NVML memory query")?,
        );
        checked(init())?;
        let _session = Session(shutdown);
        let mut devices = 0;
        checked(count(&mut devices))?;
        if devices != 1 {
            return Err("VRAM preflight requires an unambiguous single NVIDIA device".into());
        }
        let mut device = null_mut();
        checked(handle(0, &mut device))?;
        let mut memory = Memory::default();
        checked(info(device, &mut memory))?;
        if memory.total == 0 || memory.free > memory.total {
            return Err("Invalid NVIDIA memory snapshot".into());
        }
        Ok(MemoryBudget {
            available: memory.free,
            required,
        })
    }
}

fn required_bytes(settings: &Settings) -> Result<u64, String> {
    let model = voicepaste_core::models::find(&settings.model)?;
    let parakeet = settings.model == voicepaste_core::models::PARAKEET_ID;
    let weights: u64 = model
        .files
        .iter()
        .filter(|file| {
            if parakeet {
                matches!(
                    file.path.as_str(),
                    "encoder-model.onnx"
                        | "encoder-model.onnx.data"
                        | "decoder_joint-model.onnx"
                        | "nemo128.onnx"
                )
            } else {
                file.path == "model.bin"
            }
        })
        .map(|file| file.bytes)
        .sum();
    if weights == 0 {
        return Err("No GPU memory estimate for this model".into());
    }
    // Conservative admission estimate for the pinned CT2 FP16 / ONNX FP32
    // backends: model bytes + 1 GiB workspace/headroom, plus decoder beam buffers.
    // This is not a reservation or an exact peak-memory guarantee.
    let mib = 1024 * 1024;
    let decoder = if parakeet {
        0
    } else {
        u64::from(settings.beam_size) * 64 * mib
    };
    Ok(weights + 1024 * mib + decoder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use voicepaste_core::settings::Device;

    #[test]
    fn estimates_follow_pinned_backend_weights_and_beam_without_changing_settings() {
        let mut settings = Settings::initial().unwrap();
        settings.device = Device::CudaAuto;
        settings.model = "large-v3-turbo".into();
        let turbo = required_bytes(&settings).unwrap();
        settings.model = "large-v3".into();
        let large = required_bytes(&settings).unwrap();
        assert!(large > turbo);
        settings.beam_size += 1;
        assert_eq!(required_bytes(&settings).unwrap() - large, 64 * 1024 * 1024);
        settings.model = voicepaste_core::models::PARAKEET_ID.into();
        let parakeet = required_bytes(&settings).unwrap();
        assert!(parakeet > 1024 * 1024 * 1024);
        settings.beam_size += 1;
        assert_eq!(required_bytes(&settings).unwrap(), parakeet);
        assert_eq!(settings.device, Device::CudaAuto);
    }

    #[test]
    #[ignore = "requires installed NVIDIA driver and a single GPU; read-only, no model allocation"]
    fn installed_driver_reports_memory_without_loading_a_model() {
        let settings = Settings::initial().unwrap();
        let started = std::time::Instant::now();
        let memory = budget(&settings).unwrap();
        eprintln!(
            "VRAM preflight: {} MiB free / {} MiB estimated, query {:?}",
            memory.available / 1048576,
            memory.required / 1048576,
            started.elapsed()
        );
        assert!(memory.required > 0);
    }
}
