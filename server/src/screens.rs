//! The screens the program carries. They belong to the program and not to the
//! library, so the library, which takes minutes to compile for a release, does
//! not wait for the frontend.

use rust_embed::{Embed, EmbeddedFile};

/// Embedded static files from the Next.js build output, as `build.rs` carries
/// them: every file that shrinks is stored gzipped under `<name>.gz`.
#[derive(Embed)]
#[folder = "$OUT_DIR/screens/"]
#[allow_missing = true]
struct Assets;

pub fn get(name: &str) -> Option<EmbeddedFile> {
    Assets::get(name)
}
