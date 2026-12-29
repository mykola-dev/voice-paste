<p align="center">
  <img src="apps/voicepaste/assets/icon.png" alt="Voice Paste" width="96" height="96">
</p>

<h1 align="center">Voice Paste 2</h1>

<p align="center">
  <em>Speak. Stop. Paste.</em>
</p>

<p align="center">
  Built to make interacting with agentic tools several times faster, VoicePaste lets you dictate prompts, code, commands and messages for vibe coding, computer use, and chats with AI agents. It transcribes locally and pastes your words wherever you're typing.
</p>

<p align="center">
  <a href="https://github.com/mykola-dev/voice-paste/releases"><img src="https://img.shields.io/badge/Download-Windows-0078D6?logo=windows&logoColor=white" alt="Download for Windows"></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Built_with-Rust-CE422B?logo=rust&logoColor=white" alt="Built with Rust"></a>
</p>

https://github.com/user-attachments/assets/fab84116-ae55-4019-8e6d-b59ed1ddcb68

## 🎙️ Your voice, wherever you type

Press a hotkey, speak naturally, press it again — your words are transcribed
and pasted into the active app. Pause as long as you need: you decide when to stop.

- 🌍 English, Ukrainian and bilingual dictation.
- ⚡ Local transcription: TinyASR on any Windows CPU, or Whisper with NVIDIA CUDA on Windows and Metal on Apple Silicon.
- 🫥 Lives in the system tray or menu bar; the recording overlay stays out of your way.
- 📦 Portable Rust app. No Python or .NET installation.

## 🚀 Quick start: Windows

1. Download the **Windows x64 ZIP** from [Releases](https://github.com/mykola-dev/voice-paste/releases).
2. Extract the application ZIP (`VoicePaste-<version>-windows-x86_64.zip`) to a writable folder and run **`VoicePaste.exe`**.
3. Allow initial preparation to finish: the app downloads the selected model and its verified inference runtime. CPU skips GPU libraries; Whisper skips the Parakeet CUDA extension.
4. Focus your editor, chat or terminal. Press <kbd>ScrollLock</kbd>, speak,
   then press <kbd>ScrollLock</kbd> again to transcribe and paste.

Press <kbd>Esc</kbd> during recording to discard it without pasting.
Open **Settings** from the tray to change the hotkey, model, language or appearance.

On Windows, **Parakeet TDT v3** is also available under Transcription → Model.
It runs locally on CPU (INT8) or NVIDIA CUDA (FP32); Auto prefers CUDA and reports
CPU fallback when GPU initialization fails. CUDA-only never switches to CPU.
It detects language automatically and downloads about 3.0 GiB of verified CPU/GPU
model files when selected and saved. Whisper beam size and
initial prompts are preserved but inactive for Parakeet.

**TinyASR** is the default model for new Windows installations: 37 MiB, CPU only. It needs one language per
recording or phrase: English and Ukrainian modes force it; Auto and bilingual modes
detect it first. Use bilingual mode when dictating whole English phrases: forced
Ukrainian can return no text for them. Beam size applies. The custom initial prompt works
as a word list: separate up to 64 names or terms with commas or lines and keep beam size
at 2 or more. Device, quantization and VAD settings are preserved but inactive.

**Transcription mode** in Settings → Transcription offers three joined buttons:

- **After Stop:** record first, then transcribe the full recording and paste once.
- **Chunked:** transcribe chunks while recording, join all finalized text, then paste once after Stop. The clipboard stays unchanged until the complete text is ready.
- **Live paste:** paste finalized blocks while recording. Keep the original window active; deferred blocks are combined for another attempt. Keyboard dispatch cannot confirm acceptance by every editor.

Both chunked modes share context-preserving finalization: after about 20 seconds,
before a span would exceed 30 seconds, or on Stop. Multiple phrases are decoded
together; a single completed phrase is reused. **Phrase pause** (default 600 ms)
and **Silence threshold** (default -40 dBFS) apply to both modes. Escape cancels
pending text, including while finishing. Existing saved mode choices are preserved;
Chunked is the default for new settings. It avoids intermediate clipboard/paste
operations and keeps the complete transcript available for one manual paste if the
final keyboard delivery fails (provided writing the clipboard succeeds).

See [Changelog](CHANGELOG.md) for release notes.

On Windows, **Quantization** in Settings → Transcription controls Whisper's GPU weights:

- **Off:** full FP16 weights. Loads faster, but can stall when a game fills GPU memory.
- **Auto** (default): checks free GPU memory each time the model loads, and uses INT8 when full weights may not fit.
- **Always:** INT8 weights, about half the GPU memory; wording may differ slightly.

If CUDA still fails or stalls, CUDA Auto continues on CPU with a notification.

**Requirements:** Windows x64. The default TinyASR model needs no GPU. Whisper and Parakeet
use CUDA only by default, which needs a compatible NVIDIA GPU and driver; choose CPU in
Settings without one. To configure the device before loading a model, run `VoicePaste.exe --settings`.

Your settings, models and reusable inference runtimes live in `data/` beside the app.
Keep that folder when upgrading; unchanged runtime versions are reused without another download.
Quit the app before replacing files. First setup needs internet; prepared models and runtimes work offline.
The separate **Inference runtimes** release holds optional setup assets; it is not
the application download.
For offline setup, put the matching runtime ZIPs listed in `runtime-catalog.json` into
`data/runtimes/downloads/` before launch, and retain the selected model files.

## 🛠️ Build it yourself

Run **`build-portable-windows.bat`** from the repository root. It builds a Release
portable app in `build/release/` without creating a ZIP or starting or stopping the app.
Requires Rust and MSVC/Windows SDK; native runtime files are acquired automatically.
No PowerShell or Bash is needed. See the
[Windows build guide](docs/build-windows.md#build-and-checks-windows-x64).

### macOS beta: build and install

The Apple Silicon port is a **beta**, built locally from the `master` branch.
It requires macOS 26 or later, an Apple Silicon Mac, Git, and full Xcode with
its Metal tools selected and set up. Intel Macs are not supported. Allow disk
space for the build and a full-size Whisper model (roughly 1.6–3.1 GB, plus
temporary files). The user reports that macOS is working; the complete device
acceptance and distribution qualification remain in progress.

TinyASR and Parakeet are not supported on macOS yet; only the Whisper models are available there.

In Terminal:

```sh
git clone https://github.com/mykola-dev/voice-paste.git
cd voice-paste
./build-macos-preview.sh
open build/release/VoicePaste.app
```

The script asks before downloading a repository-local Rust toolchain or CMake
if needed; Cargo also fetches the locked build dependencies. It does not install
Xcode or download speech models. On first launch, the selected model downloads
automatically as on Windows; retries do not require download confirmation.
Grant Accessibility access for the recording hotkey and paste,
and Microphone access when starting a recording. The default key is
<kbd>Right Option</kbd>; press it again to stop, or <kbd>Esc</kbd> to cancel.
Settings and Quit are available from the menu-bar icon.

This beta is ad-hoc signed, not notarized, and macOS may block it. Do not
change security policies to run it. After rebuilding, an old Accessibility entry
may need to be removed and the new app added, subject to your device's policy.
Settings and models are stored under `~/Library/Application Support/VoicePaste/`.
To update, quit the app, preserve that data, and move the existing
`build/release/VoicePaste.app` aside before pulling and running the build script
again. See the [macOS beta guide](docs/macos-preview.md) for details and known limits.

## 🔒 Privacy and local data

- Transcription runs locally. Downloading model files requires a network connection;
  the download server can see the request and your network address.
- Dictation uses the system clipboard. The transcript remains there after pasting
  and may be retained by clipboard history, other apps or system sync.
- Recordings use temporary local WAV files. Failed recordings may be retained for
  recovery, and a crash can leave a temporary file behind.
- Settings, including custom prompts, are stored locally. Local statistics include
  metadata such as model, language, timing and word counts, not the transcript or audio.
- Native worker diagnostics are not filtered for sensitive content: on Windows they
  go to the host log (with best-effort rotation), and on macOS to host stderr,
  whose destination depends on the launcher. A diagnostic containing a transcript
  or prompt has not been demonstrated, but cannot be ruled out. Inspect diagnostics
  before sharing them.

## 🧰 Stack & acknowledgements

Built with **Rust**, using [GPUI](https://www.gpui.rs/) for GPU-accelerated UI
and [GPUI Kit](https://github.com/longbridge/gpui-kit) for components and assets.
Huge thanks to the Zed team, the GPUI Kit developers and all contributors for
making these open-source tools available! ❤️

## 🗺️ Roadmap

- [x] Apple Silicon macOS port — **beta**; device acceptance and distribution remain in progress.
- [ ] Linux port.

See [TODO.md](TODO.md) for known issues and remaining beta work.

## 📄 License

VoicePaste is free software under the [GNU GPL v3 or later](LICENSE), with an
[additional permission](LICENSE-EXCEPTION.md) to combine VoicePaste's own code with the
NVIDIA CUDA, Intel OpenMP and Microsoft C++ runtimes. Third-party components and
model weights keep their own licenses.

<p align="center">
  <a href="docs/README.md">📖 Documentation</a> ·
  <a href="TODO.md">🚧 Known issues &amp; unfinished work</a> ·
  <a href="https://github.com/mykola-dev/voice-paste/issues">🐛 Report a bug</a>
</p>
