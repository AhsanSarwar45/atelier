//! Where the models are and how they are loaded.
use std::fs::File;
use std::io::{Error, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::path::PathBuf;

use crate::Result;

/// How many processor threads one model uses.
pub const THREADS: i32 = 4;

/// The folder with one folder of model files per download id.
pub struct Folder(pub PathBuf);

impl Folder {
    /// The library ends the whole process when a model file is missing, so every path goes through here.
    pub fn file(&self, name: &str) -> Result<String> {
        let path = self.0.join(name);
        if !path.is_file() {
            return Err(format!("The model file {} is missing", path.display()));
        }
        path.into_os_string().into_string().map_err(|path| format!("The path {} is not valid text", path.display()))
    }
}

/// Loads a model on its first use.
pub fn loaded<T>(slot: &mut Option<T>, load: impl FnOnce() -> Result<T>) -> Result<&T> {
    let model = match slot.take() {
        Some(model) => model,
        None => load()?,
    };
    Ok(slot.insert(model))
}

/// Settings for onnxruntime, which the library only reads from a file. This one exists in memory only.
pub struct Settings(File);

impl Settings {
    pub fn new(text: &str) -> Result<Self> {
        // SAFETY: the name is a valid string, and the new descriptor belongs to nobody else.
        let mut file = unsafe {
            let descriptor = libc::memfd_create(c"settings".as_ptr(), libc::MFD_CLOEXEC);
            if descriptor < 0 {
                return Err(Error::last_os_error().to_string());
            }
            File::from_raw_fd(descriptor)
        };
        file.write_all(text.as_bytes()).map_err(|error| error.to_string())?;
        Ok(Self(file))
    }

    /// The provider that runs a model on the processor with these settings.
    pub fn provider(&self) -> String {
        format!("cpu:/proc/self/fd/{}", self.0.as_raw_fd())
    }
}
