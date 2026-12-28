//! Consumer-owned memory snapshot and weight-precision decision; no native APIs.
use voicepaste_core::settings::Quantization;

#[derive(Clone, Copy, Debug)]
pub(super) struct MemoryBudget {
    pub available: u64,
    /// Estimate for full FP16 weights, workspaces and allocation headroom.
    pub required: u64,
}

/// Resolve Auto once per model load. Low memory never moves work to the CPU:
/// it only selects smaller weights, as does unavailable telemetry.
pub(super) fn quantize(
    choice: Quantization,
    query: impl FnOnce() -> Result<MemoryBudget, String>,
) -> (Quantization, Option<String>) {
    if choice != Quantization::Auto {
        return (choice, None);
    }
    match query() {
        Ok(memory) => {
            let resolved = if memory.available >= memory.required {
                Quantization::Off
            } else {
                Quantization::Always
            };
            let mib = 1024 * 1024;
            let detail = format!(
                "Auto quantization: {resolved:?} ({} MiB GPU memory free, full precision needs about {} MiB)",
                memory.available / mib,
                memory.required / mib
            );
            (resolved, Some(detail))
        }
        Err(error) => (
            Quantization::Always,
            Some(format!("Auto quantization: Always ({error})")),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_uses_full_precision_only_with_known_sufficient_memory() {
        for (available, expected) in [(1, Quantization::Always), (2, Quantization::Off)] {
            let memory = MemoryBudget {
                available,
                required: 2,
            };
            assert_eq!(quantize(Quantization::Auto, || Ok(memory)).0, expected);
        }
        let unknown = quantize(Quantization::Auto, || Err("no telemetry".into()));
        assert_eq!(unknown.0, Quantization::Always);
        assert!(unknown.1.unwrap().contains("no telemetry"));
    }

    #[test]
    fn explicit_choices_never_query_memory() {
        for choice in [Quantization::Off, Quantization::Always] {
            assert_eq!(
                quantize(choice, || panic!("explicit choice queried memory")),
                (choice, None)
            );
        }
    }
}
