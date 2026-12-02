pub mod models;
pub mod phrases;
pub mod runtime_assets;
pub mod settings;
pub mod waveform;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SessionId(pub u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Idle,
    Recording(SessionId),
    Transcribing(SessionId),
    /// Capture has stopped; ordered live phrase insertion is still cancellable.
    Draining(SessionId),
}
pub mod statistics;
