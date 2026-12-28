//! sherpa-onnx-sys downloads its static libraries without checking them. This runs after that
//! download, and before anything links or runs them, and stops the build on a wrong checksum.
use std::path::{Path, PathBuf};
use std::process::Command;

const ARCHIVE: &str = "sherpa-onnx-v2.0.4-linux-x64-static-lib.tar.bz2";
const SHA256: &str = "26b2dcc7d07885bf3d0662c656bd6f8bdd24f83dad024fead68b1571aba052ed";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=SHERPA_ONNX_LIB_DIR");
    println!("cargo:rerun-if-env-changed=CARGO_TARGET_DIR");
    // Whoever names a folder of libraries has chosen them.
    if std::env::var_os("SHERPA_ONNX_LIB_DIR").is_some() {
        return;
    }
    let archive = target().join("sherpa-onnx-prebuilt").join(ARCHIVE);
    println!("cargo:rerun-if-changed={}", archive.display());
    let found = Command::new("sha256sum").arg("--").arg(&archive).output().expect("sha256sum is needed for the build");
    let found = String::from_utf8_lossy(&found.stdout);
    // sha256sum starts the line with a backslash when it escapes the file name.
    let found = found.trim_start_matches('\\').split(' ').next().unwrap_or_default();
    assert!(
        found == SHA256,
        "{} has the checksum \"{found}\" instead of {SHA256}. Run `cargo clean` before the next build.",
        archive.display()
    );
}

/// The target folder, found the way sherpa-onnx-sys finds it.
fn target() -> PathBuf {
    if let Some(folder) = std::env::var_os("CARGO_TARGET_DIR") {
        return folder.into();
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let target = out.ancestors().find(|path| path.file_name().is_some_and(|name| name == "target"));
    target.map_or_else(|| out.clone(), Path::to_path_buf)
}
