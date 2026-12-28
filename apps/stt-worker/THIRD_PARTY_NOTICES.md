# Source attribution (partial inventory)

Parakeet TDT v3 weights: NVIDIA, CC-BY-4.0,
https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3
The INT8 ONNX export and NeMo frontend are distributed by Ilya Stupakov:
https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx
The graph ABI reference is onnx-asr at
https://github.com/istupakov/onnx-asr/tree/0f2e6efc380e4eeef6f63df97fff3f7cc6813cff
Copyright (c) 2025 Ilya Stupakov. Its code and frontend are under the MIT
license reproduced below. Model weights retain NVIDIA's CC-BY-4.0 terms:
https://creativecommons.org/licenses/by/4.0/
The model files are downloaded separately, not bundled with the application.

TinyASR (Dmytro Karaush; vendored in crates/tinyasr_vendored) is linked only into the
separate voicepaste-tinyasr-worker program and is licensed GPL-3.0-or-later, as are its
separately downloaded weights:
https://github.com/dkaraush/tinyasr
https://huggingface.co/TelegramMessenger/TinyASR
Complete corresponding source of VoicePaste and both workers: the source archive of the
matching version tag at https://github.com/mykola-dev/voice-paste/releases
See LICENSE and LICENSE-EXCEPTION.md for the terms.

The frontend, VAD segmentation and Whisper decoding/tokenizer policy are adapted
from faster-whisper 1.2.1:
https://github.com/SYSTRAN/faster-whisper/tree/65882eee9f5cdbeeb2d877f1131d48cf241b327d
Its VAD implementation in turn credits https://github.com/snakers4/silero-vad.

MIT License

Copyright (c) 2023 SYSTRAN

The macOS worker also links whisper.cpp 1.8.3 and its bundled GGML, distributed
through locked `whisper-rs-sys` 0.15.0, under this same MIT license:

Copyright (c) 2023-2024 The ggml authors

The shared offline dictation span/finalization algorithm is adapted from Orca:
https://github.com/stablyai/orca/tree/9d61410617216f202b6af272abc04a3c0f72bb12/src/main/speech
(`stt-transcribe-cpp-recognizer.ts`, `stt-offline-audio-chunker.ts`), under
this same MIT license:

Copyright (c) 2026 Lovecast Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

Native binaries, model weights and Rust dependencies retain their respective
licenses. This notice is not a completed portable-release license inventory.

## whisper-rs 0.16.0 and whisper-rs-sys bindings (Unlicense)

https://codeberg.org/tazz4843/whisper-rs

This is free and unencumbered software released into the public domain.

Anyone is free to copy, modify, publish, use, compile, sell, or
distribute this software, either in source code form or as a compiled
binary, for any purpose, commercial or non-commercial, and by any
means.

In jurisdictions that recognize copyright laws, the author or authors
of this software dedicate any and all copyright interest in the
software to the public domain. We make this dedication for the benefit
of the public at large and to the detriment of our heirs and
successors. We intend this dedication to be an overt act of
relinquishment in perpetuity of all present and future rights to this
software under copyright law.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS BE LIABLE FOR ANY CLAIM, DAMAGES OR
OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE,
ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
OTHER DEALINGS IN THE SOFTWARE.

For more information, please refer to <https://unlicense.org>
