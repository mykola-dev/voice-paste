# Vendored TinyASR engine

Unmodified `src/`, `README.md` and `LICENSE` from
https://github.com/dkaraush/tinyasr at `39021c5372df3d311c9968583c60331e03ab097b`
(GPL-3.0-or-later, Dmytro Karaush). `Cargo.toml` was modified on 2026-12-28: it adds the `[lints.rust]` table
and drops the unused C headers and release profile.

The published crate 0.1.0 has no vocabulary biasing (`set_context_phrases`), and a
Cargo Git dependency would download every model in the upstream repository. Return to
the registry crate once a release contains this API.
