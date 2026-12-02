# Native inputs for Windows portable builds

`cargo xtask prepare` and `cargo xtask package --release` use the same acquisition
code and the single lock file [`xtask/native-inputs.json`](../xtask/native-inputs.json).
No private native bundle, pip, Python installation, CUDA SDK installation or legacy
application is used. Official wheels are opened only as ZIP archives of native
DLLs/license text; Python extensions and package dependencies are not installed.

## Inputs and ownership

- CT2 **4.7.1** and Intel OpenMP: pinned official CTranslate2 Windows wheel.
- CT2 headers/license: source revision `226c95d94e660c48b11c62e108886b7ef76d589d`.
- cuBLAS **12.9.1.4**: NVIDIA redistributable archive.
- ONNX Runtime GPU **1.25.1**: pinned official Windows wheel, extracted as native
  DLLs only; CUDA/shared providers ship beside the core runtime.
- Parakeet CUDA dependencies: NVIDIA redistributable cuDNN **9.10.2.21**,
  CUDA runtime **12.9.79**, cuFFT **11.4.1.4**, NVRTC **12.9.86** (including
  its builtins DLL). No toolkit/SDK or Python package is installed.
- Intel license text: official MKL **2025.3.0** archive (no MKL DLLs ship).
- Silero v6 ONNX: existing pinned faster-whisper asset, not a speech-model download.
- VC++ Runtime: x64 `Microsoft.VC143.CRT` from the selected Visual Studio install;
  SignTool verifies Authenticode signatures. Its installed version/origin/hash is
  recorded, not falsely presented as pinned across different VS installations.
- Additional license texts have immutable upstream URLs and SHA-256 pins, including
  SIMD Utils BSD-2; original AVX header notices are retained too.

Cache: `build/cache/upstream-native/`. Prepared flat DLLs plus `include/` and `notices/`:
`build/cache/prepared-native/`. An explicit `--native-runtime-source <folder>` is supported.
Preparation uses temporary sibling staging and publishes only after validation.
Failed downloads/hash mismatches never publish partial cache entries. Existing
cache corruption fails rather than silently replacing it; offline mode never fetches.

Existing prepared folders must pass `notices/inventory.json`: schema version 1,
matching `ct2Revision`, unique safe relative paths, nonempty file sizes/SHA-256,
version, HTTPS origin and a tracked `licensePath` under `notices/` for every file.
Runtime files and matching CT2 headers are mandatory. Untracked files, unsafe
Windows paths, symlinks and reparse points fail validation.
The prepared inventory records hashes alongside the files it describes; validation
is not independent provenance for a folder writable by an untrusted party. Treat
the native build cache and explicit input folders as trusted build inputs, not as
a security boundary against a writer who can alter both files and inventory.

## Runtime distribution

`xtask/native-inputs.json` owns the DLL list and its GPU pack classification.
The worker is built first, then `xtask/src/runtime_packs.rs` creates deterministic,
content-addressed `base`, `cublas` and `parakeet-cuda` ZIPs. Base owns CPU inference,
VAD, the worker and all native notices; cuBLAS is shared by both NVIDIA backends.
The Parakeet extension owns ONNX CUDA/cuDNN and associated CUDA libraries.
CPU needs base only; Whisper CUDA needs base/cuBLAS; Parakeet CUDA needs all three.
Auto preserves its GPU-first policy and explicit CPU fallback, including CPU retries
from an already prepared GPU runtime set. CUDA-only never changes device policy.

Each pack's compressed size/hash and individual artifact sizes/hashes are compiled
into the host, including the exact worker built with it. Catalogs for other builds
cannot substitute a worker. Host-only archives include the host CRT beside the EXE,
assets, notices and a reviewable `runtime-catalog.json`; they exclude worker/native
runtime payloads, models and all personal data. Release Actions upload matching
runtime ZIPs/checksums to the stable, non-latest `runtimes` release; existing assets
are reused only when their size and GitHub SHA-256 digest match exactly. Versioned
application releases contain only the small application ZIP/checksum. Runtime assets are not
published by local builds. Changing the application version/tag is still a separate
release operation. Unpublished new runtime content is not available from that release; local runnable
builds seed matching archives from the build cache instead.

Preparation uses the existing owned job, cancellation/progress, resumable HTTPS,
exact size/SHA-256 validation and model verification receipts. ZIP extraction is
bounded, rejects extra/duplicate/unsafe/symlink entries and enforces pinned sizes.
Only verified complete directories are published. Data lives under
`data/runtimes/{downloads,packs,sets}`; file locks serialize writers, staged transfers
survive cancellation, unchanged receipts skip rehashing, and immutable complete sets
are selected before launching a worker. Hard links share unchanged native files
between device/backend sets on compatible filesystems; copies are the fallback.
Loaded DLLs are never overwritten. Changed files invalidate receipts; receipts are
a performance cache, not protection from a malicious local writer.

`cargo xtask build` refreshes the canonical runnable folder and seeds runtime
archives locally without model downloads. `--no-deploy` leaves that folder unchanged.
`cargo xtask package` also stages the application ZIP and separate runtime packs in
`build/package/`. Local caches/staging remain in `build/cache/`. Keep `data/` when
updating; application manifests never own the runtime cache. Compatible files from
an existing full `runtime/` can be reused only after pinned-hash verification.

Windows system libraries and the NVIDIA driver remain external prerequisites.
No Python environment, pip, CUDA SDK or system runtime modification is involved.

## Acceptance boundaries

Windows system libraries and the NVIDIA display driver are OS/hardware prerequisites,
not redistributable application payload. Whisper CPU/auto/CUDA behavior remains
unchanged. Parakeet adds CPU INT8 and CUDA FP32, with GPU-first Auto and explicit
CPU fallback reporting. Before Ready on CUDA, a silence warm-up checks executed
neural kernels in an owned temporary profile, then closes/removes the profile.
The ZIP excludes speech models; the existing first-run model provisioning remains.

Hashes, notice coverage and valid signatures do **not** establish legal approval.
Microsoft's runtime EULA alone is not a standalone redistribution grant; applicable
Visual Studio Distributable Code terms must be reviewed. Artwork rights and complete
native redistribution review remain open, so tag workflows create draft releases.
Clean-machine and hardware/driver testing are distinct from structural ZIP checks.
Historical evidence before runtime splitting: full workspace fmt/tests/clippy and ZIP verification passed.
The extracted ZIP's host passed `--check` with a restricted PATH. Its worker loaded
with VAD off/on; with an existing tokenizer but deliberately absent weights, both
reached the expected CT2 `model.bin` error. The VAD-on route therefore initialized
the stable ORT session before engine loading, without GPU/model downloads or any
change to the running installation. This is startup/session evidence, not actual
transcription, clean-machine or driver qualification. Stable ORT/new CRT still need
real inference qualification before claiming parity with the previous runtime.
Reproducible CT2 CUDA source builds are not implemented by this packaging task.

Parakeet qualification (2026-12-01): native CPU and RTX 4070 Ti CUDA inference
were exercised with synthetic English speech, including a 66.28-second input
decoded in bounded chunks. This does not establish Ukrainian quality, live-paste
behavior, clean-machine acceptance or the macOS backend.

Build-tool regressions: `cargo test --locked --package xtask` (no network/GPU/models).
Full Windows checks: `cargo xtask check --release`.

Runtime splitting qualification (2026-12-02): the canonical Debug package prepared
its locally seeded packs offline and transcribed an existing synthetic English WAV
through both Whisper turbo and Parakeet in CPU, CUDA Auto and CUDA-only modes.
The test uses saved model files without changing saved settings, microphone capture
or clipboard input. This is real backend inference with the restricted worker DLL
search path, not clean-machine, real speech quality, live-paste or macOS acceptance.
