# Windows build and release guide

Windows tray voice dictation, implemented in **Rust** with a separate native
GPU transcription worker. Portable Windows x64 release.

Press the configured hotkey to record, speak with pauses, then press it again
to transcribe and paste. Recording never auto-stops on silence; Escape cancels it.
English, Ukrainian and bilingual modes are supported.

## Application

- GPUI Settings: Hotkeys, Transcription, Appearance and System; shared OK/Cancel/Apply.
- Native nonactivating recording overlay with sharp timer/waveform, optional
  frosted Acrylic-style background and one shared background-transparency slider.
- CTranslate2 **4.7.1** CUDA inference, Silero v6 VAD and a resident Rust worker.
- Unicode clipboard and configurable paste shortcut; configurable hotkey and
  optional Windows sign-in startup.
- App-local configuration, models and session data in `<exe-dir>/data/`.
  Logs: `%TEMP%/VoicePaste/voicepaste.log`.

Public default settings are defined by the retained
[settings defaults](../crates/core/assets/default-settings.json), not the old
documentation. The public snapshot contains no personal prompt; existing local
`customInitialPrompt` values are loaded unchanged, and the Settings field remains
available. Fresh startup provisions TinyASR; other models are only
provisioned after explicit selection/save. Merely changing a dropdown does not
save or download a model.

## Run the portable release

Download the versioned Windows application ZIP from GitHub Releases and extract
it to a writable folder. Run `VoicePaste.exe`; the host prepares its runtime cache
automatically. Runtime asset ZIPs are hosted separately under **Inference runtimes**.
The default TinyASR model runs on CPU. Whisper and Parakeet use the saved device, CUDA-only
by default, which requires a compatible NVIDIA GPU/driver.
Model weights and inference runtimes are not included in the application ZIP:
first normal startup provisions the selected model/device and needs internet access
and sufficient disk space. Unchanged verified runtime packs are reused across updates. Use `--settings` to
open Settings without loading a model. Defaults, including device/model options,
are documented in the linked settings snapshot above.

To upgrade or move the application, quit it first and copy your existing `data/`
folder into the new extracted folder. This preserves settings, custom prompts and
downloaded models and runtimes. Never overwrite an active recording or an open Settings draft.

## Build and checks (Windows x64)

Requires Rust **1.98.1** (pinned by `rust-toolchain.toml`), Visual Studio C++ Build
Tools, Windows SDK including SignTool, and Windows' built-in `curl.exe`.
Install those developer prerequisites explicitly before building. No PowerShell,
Bash, Python, .NET application runtime or CUDA Toolkit is required by the builder.
Cargo resolves the pinned Rust toolchain; no task installs an SDK or speech model.

From the repository root, run or double-click **`build-portable-windows.bat`**.
It launches `cargo xtask build --release` and updates the runnable folder only.
GitHub Actions creates the release ZIP using `cargo xtask package --release`.
The BAT also supports the existing repository-local Rust installation under
`build/cache/rust-tools/`; otherwise Cargo must be on PATH.

```text
build-portable-windows.bat --check
cargo xtask package --release          # explicit ZIP/checksum packaging, as in CI
cargo xtask package --release --no-deploy # ZIP only; leave running installation alone
cargo xtask build                      # update complete portable Debug folder
cargo xtask build --no-deploy          # debug compilation only; runnable folder NOT updated
cargo xtask build --release            # update portable Release folder, no ZIP
cargo xtask prepare                    # acquire/verify native inputs only
cargo xtask check --release            # fmt, workspace tests, clippy
cargo xtask fmt
cargo xtask test
cargo xtask clippy
cargo xtask fetch
cargo xtask verify --archive build/package/VoicePaste-2.0.0-windows-x86_64.zip
```

`xtask/` is a standalone build-tool crate with cohesive filesystem, native-input,
process and packaging modules. It never depends on application/native ML crates.
It depends only on shared core artifact contracts, not the GUI or ML backends.
Its tests can run on Windows/Linux/macOS (`cargo test --locked -p xtask`), but
Windows application compilation/packaging requires Windows x64 with MSVC; the
separate Apple Silicon preview task builds and packages on macOS.
Nested builds exclude the already-running `xtask` executable to avoid Windows
self-rebuild locking; tests/clippy still cover the whole workspace. No copied
build-tool executable or alternate runnable output folder is needed.

Native inputs are SHA-256-pinned in `xtask/native-inputs.json`, cached under
`build/cache/upstream-native/` and prepared into `build/cache/prepared-native/`.
`--native-runtime-source <folder>` selects an explicit complete input folder;
`--ct2-include <folder>` overrides matching headers. Existing input folders must
pass the inventory check and are never silently repaired/overwritten.
`--offline` rejects missing native cache entries and disables Cargo network access
inside the task; use `cargo --offline xtask ... --offline` to make the initial
build-tool compilation offline too. See [native inputs](native-inputs.md).

Ready-to-run outputs: **`build/release/`** and **`build/debug/`**. ZIPs and SHA-256
live separately in **`build/package/`** (debug names have a `-debug` suffix). All technical inputs,
tools and temporary staging live under **`build/cache/`**; Cargo uses
`build/cache/target/`. There are no other canonical output folders.

ZIPs always come from fresh staging, never from a personal runnable folder.
The application ZIP excludes worker/runtime payloads, settings, prompts, models and sessions.
Separate content-addressed runtime ZIPs/checksums are emitted beside it. The host embeds
their exact catalog; Release Actions publish new matching runtime assets to the
non-latest `runtimes` release and reuse existing assets only after size/digest checks. Local
builds seed runtime downloads into `data/runtimes/downloads/` without network access
or model downloads; the app publishes only the selected verified runtime on setup.
Existing `data/` contents
are preserved on rebuild. Publication preflights file locks and refuses unsafe
paths/unmanaged collisions; it never terminates or launches applications.
Quit the target portable instance yourself after saving drafts/finishing recording
before updating it, or use `package --no-deploy` to produce only the ZIP in
`build/package/`. That option does NOT refresh the runnable EXEs, and the
task reports this explicitly. An existing ZIP may likewise predate a later
`build` command; only `package` refreshes it. Archives always use clean staging,
so neither existing ZIPs nor personal data are included recursively.
Keep tools and disposable diagnostics under ignored `build/cache/`.

```powershell
./build/debug/VoicePaste.exe --check    # config-only check
./build/debug/VoicePaste.exe --settings # settings without model loading
./build/debug/VoicePaste.exe            # tray application
```

Do not launch a second tray instance or interrupt recording/open Settings drafts
while updating. User acceptance of physical hotkeys, focus, scrolling and 175% DPI
remains distinct from automated tests.

## Source layout

| Directory | Purpose |
| --- | --- |
| `apps/voicepaste/` | Rust tray host, GPUI Settings and Windows adapters |
| `apps/stt-worker/` | Rust transcription pipeline and narrow native C++ bridge |
| `crates/core/` | Domain state, settings and shared policies |
| `crates/application/` | Use cases and consumer-owned ports |
| `crates/protocol/` | Bounded versioned host/worker IPC |
| `xtask/` | Shared Rust build, native preparation and portable packaging |
| `RustMigration/` | One TODO file with unfinished work |
| `docs/` | Current contracts/engineering guides and marked legacy specifications |

## Status and documentation

Windows is the production release target. Apple Silicon macOS is a working beta,
with device and distribution qualification still open; see the
[macOS guide](macos-preview.md). Linux is not implemented. Native host effects are
isolated behind platform module selection; [cross-platform readiness](cross-platform-roadmap.md)
records the boundaries and historical validation.
Reproducible native source builds, redistribution closure,
equivalent-state memory comparison and some device/model/interaction qualification
remain open. A GPUI shutdown drop-order deadlock is fixed and has a bounded
process regression; loaded-worker/busy shutdown qualification remains open.

Quick shutdown regression (isolated disposable config, no model/network/microphone):

```powershell
./tests/quit-process.Tests.ps1 -Executable ./build/release/VoicePaste.exe
```

Startup is limited to 10 seconds, exit to 5 seconds; timeout fails and cleans up
only the test's own process. It never stops a running user instance.

- [Current host details](../apps/voicepaste/README.md)
- [Native worker and build inputs](../apps/stt-worker/README.md)
- [Behavior contract](behavior.md)
- [Architecture](architecture.md)
- [Outstanding work and validation](../TODO.md)
- [Documentation index](README.md)

## GitHub release automation

Push a tag matching the workspace version, for example `v2.0.0`. The Windows
workflow builds, runs fmt/tests/clippy, uploads a CI artifact and attaches the ZIP
and SHA-256 file to a GitHub Release, then publishes it automatically as the latest
release. Manual workflow runs produce a CI artifact only.

No private native bundle or repository approval variables are required. The
builder acquires pinned official archives and installed MSVC redistributable files,
validates notices/inventory, checks app-local DLL imports, then verifies the ZIP.
The CRT set comes from the installed Visual Studio: the builder prefers the
default redist version's complete `Microsoft.VC143.CRT` set but falls back to
the newest complete VC143 (then newest complete VC*) set under `VC/Redist/MSVC`,
so a drifted default-version file on a fresh runner image no longer breaks the build.
The tag must exactly match the workspace version. The release is staged as a
draft until checksum verification and all asset uploads succeed, then published.
If uploading fails, the draft remains unpublished; rerun the failed job to retry.
The workflow never replaces assets of an already published release.
The accompanying SHA-256 file checks ZIP integrity, but a checksum distributed
alongside the ZIP is not a publisher signature and does not establish authenticity.
Windows application signing and independently verifiable release provenance remain
open; signatures checked on upstream runtime inputs do not sign the application.

`Source and build-tool checks` tests the build tool on Windows/Linux/macOS without
native ML inputs. The separate Windows release workflow runs full workspace
fmt/tests/clippy and packages Release. Collected notices and signatures are
integrity evidence, not legal approval; redistribution/artwork review and
clean-machine/GPU qualification remain maintainer acceptance tasks.
