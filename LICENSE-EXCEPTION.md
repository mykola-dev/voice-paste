# Additional permission under GNU GPL version 3 section 7

VoicePaste, Copyright (C) 2026 mykola-dev, is free software: you can redistribute it
and/or modify it under the terms of the GNU General Public License as published by the
Free Software Foundation, either version 3 of the License, or (at your option) any
later version. It is distributed without any warranty. See [LICENSE](LICENSE).

If you modify VoicePaste, or any covered work, by linking or combining it with the
NVIDIA CUDA Toolkit libraries, NVIDIA cuDNN, the Intel OpenMP runtime or the Microsoft
Visual C++ runtime (or modified versions of those libraries), containing parts covered
by the terms of their respective licenses, the VoicePaste copyright holder grants you
additional permission to convey the resulting work.

This permission covers only code owned by the VoicePaste copyright holder. It does not
apply to `crates/tinyasr_vendored`, which belongs to its own author under plain
GPL-3.0-or-later. TinyASR therefore runs in the separate `voicepaste-tinyasr-worker`
program, which must not link or load any of the proprietary libraries above.

Other third-party code, fonts, artwork and model weights keep their own licenses; see
the bundled notices.
