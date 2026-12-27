//! ffmpeg, which decodes and encodes pictures and sound.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::{process, Sift};

/// Run ffmpeg with `input` as its standard input, and give what it writes.
pub async fn run(args: &[&str], input: Option<Vec<u8>>, seconds: u64) -> Result<Vec<u8>, String> {
    let mut command = process::command("ffmpeg");
    command.args(["-v", "error", "-protocol_whitelist", "file,pipe"]).args(args);
    let done = process::run(command, input, Duration::from_secs(seconds)).await.map_err(|failed| failed.why("ffmpeg"))?;
    if done.status.success() {
        return Ok(done.out);
    }
    Err(format!("ffmpeg failed: {}", done.errors.lines().last().unwrap_or("no reason given")))
}

/// The samples of a sound, one channel.
pub async fn samples(file: &Path, rate: u32) -> Result<Vec<f32>, String> {
    channels(file, rate, 1).await
}

/// The samples of a sound with `many` channels, one after another.
pub async fn channels(file: &Path, rate: u32, many: u32) -> Result<Vec<f32>, String> {
    let (name, rate, many) = (format!("file:{}", file.display()), rate.to_string(), many.to_string());
    Ok(floats(&run(&["-i", &name, "-ar", &rate, "-ac", &many, "-f", "f32le", "-"], None, 60).await?))
}

pub fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes.chunks_exact(4).map(|four| f32::from_le_bytes([four[0], four[1], four[2], four[3]])).collect()
}

/// A folder for the files of one piece of work, removed with it.
pub struct Desk(PathBuf);

impl Desk {
    pub fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Sift {
    pub fn desk(&self) -> Result<Desk, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let folder = self.folder.join("work").join(format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&folder).map_err(|error| format!("{} could not be created: {error}", folder.display()))?;
        Ok(Desk(folder))
    }

    /// Remove what an earlier run left behind.
    pub fn clear_desks(&self) {
        let _ = std::fs::remove_dir_all(self.folder.join("work"));
    }
}
