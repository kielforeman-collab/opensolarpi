# Vendored tinyasr

Source: https://github.com/dkaraush/tinyasr
Commit: c2e03f26442ab2e4b9e14c3919a85eede2f86d84 (2026-12-29)
License: Apache-2.0 (LICENSE in this directory; upstream relicensed
from GPL-3.0 to Apache-2.0 on 2026-12-29, models included —
https://huggingface.co/TelegramMessenger/TinyASR)

Why vendored instead of a dependency:
- A cargo git dependency fetches the whole upstream repo, which
  carries ~11 GB of float32 model checkpoints.
- The crates.io `tinyasr 0.1.0` publish (2026-12-16) predates the
  relicense and is GPL-3.0-or-later, API v9 (this copy is v10).

Local changes: Cargo.toml (publish=false, rlib only, no profile
overrides, warnings allowed) a crate-level `#![allow(warnings)]` in `src/lib.rs`, and `cargo fmt` formatting of `src/`
(the workspace fmt gate covers every member; upstream is not
rustfmt-clean). No logic changes. To update: sparse-clone
upstream, copy `src/` + `LICENSE`, run `cargo fmt -p tinyasr`,
bump the commit here and in Cargo.toml.
