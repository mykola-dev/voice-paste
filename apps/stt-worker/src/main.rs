#[cfg(target_os = "windows")]
mod backend;
#[cfg(target_os = "windows")]
mod engine;
#[cfg(target_os = "windows")]
mod frontend;
#[cfg(target_os = "windows")]
mod parakeet;
#[cfg(target_os = "windows")]
mod pipeline;
#[cfg(target_os = "macos")]
#[path = "metal.rs"]
mod pipeline;
mod text;
#[cfg(target_os = "windows")]
mod vad;
mod vad_policy;

fn main() -> std::process::ExitCode {
    #[cfg(target_os = "windows")]
    use backend::Pipeline;
    #[cfg(target_os = "macos")]
    use pipeline::Pipeline;
    voicepaste_worker::main(Pipeline::open)
}
