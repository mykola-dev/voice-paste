//! Consumer-owned memory snapshot and device decision; no native APIs.
use voicepaste_core::settings::Device;

#[derive(Clone, Copy, Debug)]
pub(super) struct MemoryBudget {
    pub available: u64,
    /// Backend estimate including weights, workspaces and allocation headroom.
    pub required: u64,
}

pub(super) fn select(requested: Device, memory: Option<MemoryBudget>) -> (Device, Option<String>) {
    if requested == Device::CudaAuto
        && let Some(memory) = memory
        && memory.available < memory.required
    {
        let gib = 1024.0 * 1024.0 * 1024.0;
        return (
            Device::Cpu,
            Some(format!(
                "Using CPU: not enough free GPU memory ({:.1} GiB available; about {:.1} GiB needed).",
                memory.available as f64 / gib,
                memory.required as f64 / gib,
            )),
        );
    }
    (requested, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insufficient_memory_changes_only_auto_and_reports_why() {
        let low = Some(MemoryBudget {
            available: 1,
            required: 2,
        });
        let (device, notice) = select(Device::CudaAuto, low);
        assert_eq!(device, Device::Cpu);
        assert!(notice.unwrap().contains("not enough free GPU memory"));
        for device in [Device::CudaOnly, Device::Cpu, Device::MetalOnly] {
            assert_eq!(select(device, low), (device, None));
        }
        for memory in [
            None,
            Some(MemoryBudget {
                available: 2,
                required: 2,
            }),
        ] {
            assert_eq!(select(Device::CudaAuto, memory), (Device::CudaAuto, None));
        }
    }
}
