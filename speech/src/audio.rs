//! Reads sound through ffmpeg and writes WAV files.
use std::ffi::OsString;
use std::fs::File;
use std::io::{BufWriter, ErrorKind, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};

use crate::Result;

/// Nothing is read after this many seconds of one recording.
const LONGEST: u32 = 8 * 3600;

/// A recording that ffmpeg hands over a little at a time, so that its length does not matter.
pub struct Recording {
    ffmpeg: Child,
    sound: ChildStdout,
}

impl Recording {
    pub fn open(path: &Path, rate: u32, channels: u32) -> Result<Self> {
        if !path.is_file() {
            return Err(format!("There is no file {}", path.display()));
        }
        // With "file:", ffmpeg cannot take a part of the name for a protocol or an option.
        let mut name = OsString::from("file:");
        name.push(path);
        let mut ffmpeg = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-protocol_whitelist", "file,pipe", "-i"])
            .arg(name)
            .args(["-t", &LONGEST.to_string(), "-ar", &rate.to_string(), "-ac", &channels.to_string(), "-f", "f32le", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| match error.kind() {
                ErrorKind::NotFound => "ffmpeg is not installed".into(),
                _ => format!("ffmpeg could not be started: {error}"),
            })?;
        let sound = ffmpeg.stdout.take().ok_or("ffmpeg has no output")?;
        Ok(Self { ffmpeg, sound })
    }

    /// The next `most` values, or fewer at the end.
    pub fn next(&mut self, most: usize) -> Result<Vec<f32>> {
        let mut bytes = Vec::with_capacity(most.min(1 << 20) * 4);
        self.sound.by_ref().take(most as u64 * 4).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
        if bytes.len() < most * 4 && !self.ffmpeg.wait().is_ok_and(|status| status.success()) {
            return Err("The audio could not be decoded".into());
        }
        Ok(bytes.chunks_exact(4).map(|four| f32::from_le_bytes([four[0], four[1], four[2], four[3]])).collect())
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.ffmpeg.kill();
        let _ = self.ffmpeg.wait();
    }
}

/// Writes 32-bit float samples, so that nothing is clipped. All channels have the same length.
pub fn write(path: &Path, rate: u32, channels: &[&[f32]]) -> Result<()> {
    let save = || -> std::io::Result<()> {
        let too_long = |_| std::io::Error::new(ErrorKind::InvalidInput, "the sound is too long for a WAV file");
        let count = channels.len() as u32;
        let data = u32::try_from(channels.iter().map(|channel| channel.len() * 4).sum::<usize>()).map_err(too_long)?;
        let mut file = BufWriter::new(File::create(path)?);
        file.write_all(b"RIFF")?;
        file.write_all(&data.saturating_add(36).to_le_bytes())?;
        file.write_all(b"WAVEfmt ")?;
        file.write_all(&16u32.to_le_bytes())?;
        file.write_all(&3u16.to_le_bytes())?; // floating point
        file.write_all(&(count as u16).to_le_bytes())?;
        file.write_all(&rate.to_le_bytes())?;
        file.write_all(&(rate * count * 4).to_le_bytes())?;
        file.write_all(&(count as u16 * 4).to_le_bytes())?;
        file.write_all(&32u16.to_le_bytes())?;
        file.write_all(b"data")?;
        file.write_all(&data.to_le_bytes())?;
        for at in 0..channels.first().map_or(0, |channel| channel.len()) {
            for channel in channels {
                file.write_all(&channel[at].to_le_bytes())?;
            }
        }
        file.flush()
    };
    save().map_err(|error| format!("{} could not be written: {error}", path.display()))
}
