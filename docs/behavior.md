# Application behavior contract

## Dictation and paste

- Resident tray app without a normal-use console. Hotkey toggles manual recording;
  silence never auto-stops it. Debounce is 300 ms; busy transcription ignores toggle.
- UI hotkey choices: ScrollLock, Numpad0, Right Alt, Right Ctrl, F8 and F12. Preserve
  existing parser-supported config combinations, conflict handling and rollback.
  On macOS the choices are Right Option (default), Right Command, F8 and F12;
  a previously saved Right Control selection resolves to Right Option on load.
- In the default mode, Escape cancels only the current recording, consuming the relevant key sequence;
  cancellation must not transcribe, paste or change the clipboard.
- Capture the target focus before recording. The overlay must never activate or
  steal focus. Restore the target before paste; on restoration failure, use current
  focus. Click-through is optional, not a new research requirement.
- Unicode clipboard plus Ctrl+V, Ctrl+Shift+V or Shift+Insert on Windows, or Cmd+V
  on macOS. Do not restore the
  old clipboard; failed injection leaves the result available for manual paste.
  Clean up injected modifiers and report errors rather than pretending success.
- Startup/audio/STT/no-speech errors return to a usable state. Stale session/worker
  results must never mutate the clipboard or paste.

### Optional live phrase insertion

- Settings → Transcription offers one three-segment “Transcription mode” selector:
  “After Stop” records the full audio before transcription and pastes once;
  “Chunked” transcribes/finalizes chunks while recording, joins finalized text in
  order, waits for all pending work after Stop and pastes the whole text once;
  “Live paste” inserts finalized blocks while recording.
  Chunked mode never changes the clipboard before the final combined paste.
  Both segmented modes use the same phrase/span/worker pipeline and expose the
  pause/threshold controls; After Stop hides them. Escape cancels retained text.
  The session snapshots the mode and all options at Start. Legacy disabled
  settings select After Stop, legacy enabled/absent settings retain Live paste.
  The optional pasteOnStop field selects Chunked only when segmentation is enabled.
  New settings default to Chunked; existing saved modes and prompts remain unchanged.
- Pause: 200–2000 ms, default 600 ms. Silence threshold: -70 to -15 dBFS, default
  -40 dBFS, measured as RMS of actual 16-kHz PCM in 20-ms frames (independent of
  overlay gain). It is an audio-level threshold, not Silero's speech probability.
  Segmenting uses the shared recording writer, without loading native ML into
  the host or competing with inference. Optional worker Silero filtering is unchanged.
- Keep up to 400 ms before detected speech. Require at least 260 ms of speech
  before a pause cut; Stop flushes an open phrase even if it is shorter. Bound
  phrases to 30 seconds, preferring the quietest 100-ms window in the final five
  seconds, retaining the tail without overlap. Silence between phrases is omitted
  from inference; the full original PCM remains the recovery source until success.
- Orca-style offline finalization: phrase decodes produce an internal preview
  used for reuse and pacing only; it is not shown in the overlay. Accumulate phrase PCM
  in a span capped at 30 seconds. Finalize when captured audio advances 20 seconds
  past the last coverage report, before adding a phrase would exceed the span
  bound, or on Stop. Decode multiple phrases together for punctuation/context;
  reuse the result when there is exactly one already decoded phrase. Stop's open
  tail is decoded only for finalization, without a redundant preview pass.
  Paste each final once dispatched; never rewrite already inserted text or strip punctuation
  heuristically. This can delay the first paste; preview text is never pasted.
- Capture continues during decoding. Finalized preview/final WAV jobs and reuse
  markers share one FIFO and one native request in flight. The capture queue holds
  eight jobs; the application backlog holds 4096 disk-backed jobs, so a stalled GPU
  or slow CPU recovery delays text without ending the recording. Stop can fold both
  queues and up to six bounded resampler/finalization jobs into the drain queue.
  Exhausting the backlog is a visible
  error with recoverable original audio. The whole recording is never replayed
  automatically. `Draining` ignores toggles but accepts Escape.
- After two consecutive preview decodes take longer than the input interval they
  cover (including omitted silence), disable pause cuts for this session only.
  Measure VAD/preparation/inference work, excluding model loading and queue wait.
  Keep the 30-second hard bound and Stop flush. Fast results reset the counter;
  finals, duplicates and stale results cannot trigger the policy. A new recording
  restores pause cuts. This scheduling policy does not guarantee faster inference.
- In Chunked mode, only finalized blocks enter the retained transcript; previews
  never enter it. Empty finals do not clear it. The retention bound is the same
  4 MiB as deferred Live text. After drain, the one paste uses the ordinary target
  restoration/clipboard fallback policy, and is not automatically repeated on
  failure. When clipboard writing succeeds, the entire transcript is available
  for manual paste even if keyboard delivery fails.
- Session/chunk/request/worker-generation checks reject stale, repeated or
  out-of-order results before preview or paste. Empty finals do not modify the clipboard.
  Join nonempty finalized blocks with a space, except before closing punctuation.
- Escape discards pending phrases and stops the worker reader before deleting
  disposable chunk files. Text already inserted stays; there is no rollback or
  automatic whole-recording retry. Shutdown, capture/STT/queue/ambiguous paste errors retain
  the original audio, rather than replaying already inserted text.
- Live insertion requires the original window (Windows) or application (macOS)
  to be foreground immediately before keyboard dispatch. It does not activate a
  background target or paste into another application. Once-after-Stop delivery
  retains its original restore/current-focus fallback policy.
- If no paste keystroke was posted (focus mismatch, clipboard failure, or blocked
  input), keep the finalized text and append subsequent finals in order with the
  same spacing rules. Retry on the next nonempty final and once after Stop/drain,
  even if Stop produces no new audio. Do not busy-retry while recording. Retain
  up to 4 MiB of uninserted UTF-8 text; overflow stops with recoverable original audio.
  After the last failed attempt, report the error and retain the original audio.
  When clipboard writing succeeds, it contains the entire uninserted remainder
  for one manual paste; already dispatched blocks are excluded. A clipboard write
  failure is reported explicitly and cannot guarantee this fallback.
- Switching windows/applications does not stop recording or decoding. Escape
  drops pending retries; stale completions cannot restore them. The overlay stays
  nonactivating. Keyboard dispatch is not proof that an arbitrary editor accepted
  text: silent rejection and field/caret changes inside a target are not detected.
  Partial Windows injection is ambiguous and stops with recovery instead of
  risking duplicate insertion through automatic retry. Native focus/paste and
  visual acceptance remain device checks; deterministic/native-worker tests do
  not prove them.
- Statistics describe successful nonempty native decode calls, including preview
  and finalization work. Audio seconds can include the same speech in both passes;
  they represent processed audio rather than unique recording duration. Reused
  one-phrase finals do not create another native request or statistics sample.

## Audio, model and worker policy

- Default microphone; transcription input is 16 kHz mono PCM16 WAV. Display gain
  never changes saved PCM. Stream capture to owned temporary files; clean up after
  success or cancel and retain failed recordings for recovery. Ambiguous old or
  retained recordings are not automatically deleted; no fixed recording-duration/
  silence timeout.
- Models: `large-v2`, `large-v3` and `large-v3-turbo`, pinned by the core model catalog.
  The Settings dropdown shows them with a Whisper prefix; saved configs and
  on-disk folders keep the short ids.
  Fresh startup provisions only the default model (TinyASR on Windows, large-v2 on
  macOS); alternatives require explicit save or
  provisioning request. Dropdown edits and availability checks are read-only.
  Both platforms provision the saved model automatically on initial preparation
  and after saving a different model, without a confirmation prompt. A retry after
  failure or cancellation also requires no confirmation; errors are still reported.
  File-only mode remains offline, and builds and Settings-only mode do not download.
- Windows application ZIPs contain the host and its immediate dependencies. Initial
  preparation also obtains verified inference runtimes for the saved model/device:
  CPU needs base; Whisper CUDA adds cuBLAS; Parakeet CUDA adds its ONNX CUDA/cuDNN
  extension. Saving a different device invalidates preparation at idle. Settings-only
  and file-only modes do not download runtimes. Cancellation/retry uses the existing
  preparation controls; complete unchanged runtime packs survive application updates
  in `data/`. No worker launches from a partial runtime, and CPU recovery reuses
  an already verified compatible GPU set without a network operation.
- Windows also offers `parakeet-tdt-0.6b-v3` (Parakeet TDT v3): pinned INT8 and FP32
  encoder/joint, external FP32 weights, vocabulary and NeMo frontend ONNX graphs.
  CPU uses INT8; CUDA-only uses FP32 and fails rather than switching to CPU.
  Auto prefers CUDA and reports the actual CPU device when native GPU setup fails;
  subsequent memory/worker/timeout recovery uses the shared worker owner.
  GPU model load verifies executed encoder/joint neural kernels using a bounded
  silence warm-up profile; shape metadata, audio preparation and VAD remain CPU.
  Temporary profiles are deleted and user audio is never profiled.
  Both weight variants are provisioned together (about 3.0 GiB).
  Language detection is automatic. Whisper beam,
  forced-language and initial-prompt controls are inactive; their saved values stay
  intact. Ukrainian cleanup still follows the saved Ukrainian/bilingual setting.
  NeMo frontend preparation and TDT inference are measured separately. Batch input
  is decoded in chunks of at most 30 seconds, choosing a quiet 100-ms window in
  the final five seconds when a cut is needed. All PCM is retained in order.
  Paste remains once after Stop. Live phrase insertion is a separate planned mode.
- Both platforms offer `tinyasr-en-ru-uk` (TinyASR), pinned INT4 weights running on CPU
  only. The saved device is retained but inactive; no GPU runtime is fetched and no CPU
  fallback is reported. Segmentation is built in, so the VAD setting is inactive, as are
  quantization. The custom initial prompt is split at commas, semicolons and lines into
  vocabulary hints (the first 64; beam size 2 or more). Beam size applies. English and Ukrainian modes
  force one language. Bilingual chooses English or Ukrainian and Auto also Russian, once
  per recording or phrase, using the bundled language identification model.
  Mixed-language speech inside one phrase is not qualified. Known limitation: a long
  English phrase in forced Ukrainian mode can return no text; bilingual mode detects it.
- CPU stays CPU. On Windows, CUDA-only fails instead of silently falling back;
  Quantization (Windows, Whisper on CUDA) is Off, Auto or Always; new and existing
  settings without the field use Auto. Auto compares free VRAM with an FP16 estimate
  at each model load and uses INT8 when it is insufficient or unknown. A resident
  model keeps its precision until reloaded. This check never selects the CPU.
  Auto mode may fall back on eligible errors and reports the actual device.
  After CPU recovery, unchanged settings reuse that CPU worker across chunks
  until it is released or the model/decoding settings change. On
  macOS, Metal-only fails rather than silently falling back to CPU.
- Keep-in-memory retains/preloads the worker; disabling it releases after use.
  Settings/model changes apply at idle, never replace an active session's policy.
- English, Ukrainian, bilingual and automatic language modes; preserve VAD,
  language/token suppression, prompt combination, Ukrainian cleanup, decoding
  fallback/seek and long-audio policy. Beam size is 1–10. No accuracy/model/VAD/
  residency reductions merely to manufacture memory savings.
- IPC is serialized, bounded, versioned and session/request/generation-tagged;
  readiness/result deadlines, bounded stderr, process ownership and shutdown are
  explicit. Remaining lifecycle defects/qualification are in [TODO](../TODO.md).

## Settings and appearance

- One Dark master–detail: Hotkeys, Transcription, Appearance and System; one bold
  page heading and common draft. Footer uses OK / Cancel / Apply with equal 12 DIP
  padding and button gaps. OK saves and closes only on success; Apply saves without
  closing or resetting inputs; Cancel discards only unapplied edits (not prior
  successful Apply). Save errors keep the editable draft open. Preserve input identity, Unicode/IME,
  caret/focus, per-page scroll, window geometry and prompt height (80–600 DIP,
  absent value 140). Physical 175% DPI is the primary acceptance target.
- Model hint directly below Model follows draft selection: “The model is ready”
  or “The model needs to be downloaded”. Queries ignore stale results and never
  load/download/save a model. No permanent model Retry/Cancel controls.
- Left tray click opens Settings; right opens Start/Stop, Settings, Quit menu.
  Menu tracking must not stall recording/busy animation.
- Tray artwork: lips-source2 artwork at idle; open mouth during recording, transcription
  and model preparation. Outside the tray the open-mouth application icon is
  stable. Preserve artwork proportions/corners with no extra inset in square assets.
- System orders sections as sign-in startup, residency with readable host/worker
  memory (no combined total), debug logging, then transcription statistics.
  Memory and transcription reports share smaller muted labels and larger values.
  System includes the selected weight artifact's file size from the platform
  catalog (Windows `model.bin` or the macOS GGML file, not RAM/VRAM), logging and
  optional sign-in startup. Model size follows the draft selection without
  downloading files or saving settings; GPU memory is not displayed.
  Startup defaults off, applies on Save and rolls back on failed config replacement.
  Windows uses the current-user Run value `VoicePasteRust`; macOS uses the current
  user's `dev.mykola.voicepaste` LaunchAgent for the next sign-in.
- Base defaults are [core assets](../crates/core/assets/default-settings.json), not
  legacy docs; macOS selects its platform-specific hotkey, paste, device and model defaults.
  No personal prompt is committed; absent prompt defaults to empty.
  Existing app-local prompts/config are preserved verbatim. Save failure retains
  the draft; Cancel does not apply it. Never log prompt/transcript by default.
- Overlay: 224 × 100 logical pixels, top-right work area with 20 DIP margin,
  16 DIP corners, one-pixel border, default indicator `#E9563D`. Keep the sharp
  timer, pulsing red dot, timestamped 3.24-second waveform (capacity 512), 140 ms
  release and selected-color five-bar busy layer independent of the background.
- Overlay entry slides from the right with a 220 ms cubic ease-out and fade-in;
  exit slides right with a 160 ms cubic ease-in and fade-out. Background and sharp
  foreground share the transition; interrupted transitions reverse without a position
  jump. Exit retains the last content and does not delay recording, paste or cancel.
  The transition opacity multiplies the configured background alpha, not its setting.
- Waveform amplification in Appearance is 1–50 in integer steps, default 10.
  The audio meter supplies raw RMS. Display gain is raw RMS times the slider
  multiplier at every level, with no gain ramp or extra x2 amplification.
  The result is clamped before the existing 140 ms release; recorded PCM and
  transcription are unchanged. Baseline thickness remains 1 DIP.
  Saved gain applies on the next overlay show, not during an active recording.
- On Windows Acrylic defaults on and transparency defaults to 40%. Existing saved
  transparency values are preserved. Acrylic keeps the blur at full strength:
  0% is opaque white tint covering the blur, and 100% leaves blur without tint.
  With Acrylic off, transparency controls the ordinary white background alpha.
  Unsupported blur uses ordinary translucency at the same alpha. Save applies
  on next overlay show; Cancel has no effect. No live preview is required.
  On macOS the controls are hidden and the overlay always uses Acrylic at 100%
  transparency; previously saved values remain intact but are not applied.
- Windows data is app-local and logs are at `%TEMP%/VoicePaste/voicepaste.log`.
  macOS data uses `~/Library/Application Support/VoicePaste` and logs are at
  `~/Library/Logs/VoicePaste/voicepaste.log`. No automatic legacy-config import,
  Windows AppData fallback, system dependency installation or model download as
  a side effect of build/check/UI editing.

## Transcription performance statistics

- Each matching successful, non-empty worker transcription adds a local SQLite
  measurement to `data/transcription-stats.sqlite` under the platform's application
  data root (the executable directory on Windows, Application Support on macOS). Store model/revision,
  beam size, VAD, language mode, actual CPU/CUDA/Metal device, timestamp, inference
  microseconds, original 16 kHz audio sample count, word and Unicode character
  counts. Never store transcript, prompt or audio in this database. Failed,
  empty and mismatched results do not contribute; paste failure does not erase a
  successful transcription measurement. Database errors are logged without
  blocking delivery of the transcription.
- Measure with a monotonic worker clock after WAV reading, VAD, feature and
  initial-prompt preparation, immediately before the model's window loop, until
  final text is ready. Include every window, language detection, decoding fallback
  and text cleanup; exclude model loading, transport, clipboard/paste and database IO.
- Also measure VAD filtering and audio-to-log-mel preparation separately on the
  same successful non-empty transcriptions. Disabled VAD is absent, never a zero
  duration. Model loading measures only the successful native STT engine open,
  not worker launch, tokenizer/VAD initialization or downloads; persist once per
  validated worker Ready, including preloads without a transcription. Its count
  and mean are independent of the transcription count and use the same filters.
  Resident reuse never adds zero loading samples. Failed opens do not contribute.
- Upgrade the local SQLite schema transactionally without clearing history.
  Historical VAD/preparation timings stay NULL and do not dilute their averages;
  each new phase has its own measurement count. Show `No measurements yet` until
  a phase has data, and `Off` for VAD disabled. Hide model loading time and count
  whenever draft Keep in memory is enabled; continue collecting real loads.
- System displays lifetime count, arithmetic mean transcription milliseconds,
  mean words and input audio seconds, and total inference milliseconds divided by
  total original audio seconds. A word is a whitespace-delimited item containing
  a Unicode letter or digit; characters include spaces and are not UTF-8 bytes.
  Display mean milliseconds, words and audio seconds rounded to integers; keep
  processing milliseconds per audio second at one decimal. The configuration
  line uses the value font; device count rows read `CUDA Transcriptions: 2`
  (or CPU/Metal) with the same label/value styling as the memory report.
  VAD, preparation and loading means use integer milliseconds and the same row
  styling. The statistics explanatory paragraph is omitted.
- Queries follow draft model/revision, beam size, VAD, language and device without
  applying settings or provisioning models. Windows Auto shows CPU and CUDA
  separately; single-device choices show only their actual device. Configuration changes do not reset
  history. Ignore stale query results and refresh while Settings is open. No-data
  and database-error states are explicit; statistics updates preserve draft inputs.
- The final `Reset Stats` button immediately clears all transcription/phase and
  model-load samples across every model/revision/device/beam/VAD/language, not
  just the current filter. Both tables are deleted in one transaction; failure
  preserves history and displays an error with retry available. Disable duplicate
  reset requests and ignore statistics query completions while reset is pending;
  refresh after success. Reset is independent of Apply/Cancel, never changes
  settings, models or the resident worker, and new completions accumulate normally.
