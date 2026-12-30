//! Downloading one file whose size and checksum are known: from where an
//! earlier attempt ended, and checked before anything uses it.

use std::io::SeekFrom;
use std::path::Path;
use std::time::Duration;

use futures::StreamExt;
use reqwest::{Error, RequestBuilder};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

/// How many times in a row a connection may give nothing.
const TRIES: u32 = 5;
/// What stays free on the disk.
const SPARE: u64 = 500_000_000;

pub struct File<'a> {
    pub url: &'a str,
    pub sha256: &'a str,
    pub bytes: u64,
}

/// Where files come from.
pub trait Source: Sync {
    fn get(&self, url: &str) -> RequestBuilder;
    /// What went wrong with a request, for the user.
    fn why(&self, error: &Error) -> String {
        why(error)
    }
}

/// The client of a download: a connection that gives nothing is given up, and
/// a slow one is not.
pub fn client(user_agent: &str) -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(user_agent)
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .build()
        .unwrap_or_default()
}

/// Download `file` to `part`, and check it. A file with a wrong checksum is
/// removed; after any other failure `part` keeps what arrived.
pub async fn fetch(source: &impl Source, file: &File<'_>, part: &Path, progress: impl Fn(u64)) -> Result<(), String> {
    receive(source, file, part, progress).await?;
    let sum = tokio::task::spawn_blocking({
        let part = part.to_path_buf();
        move || checksum(&part)
    }).await.map_err(|error| error.to_string())??;
    if sum != file.sha256 {
        let _ = tokio::fs::remove_file(part).await;
        return Err("The checksum of the file is wrong".into());
    }
    Ok(())
}

/// Why the disk that holds `folder` cannot take `needed` more bytes.
pub fn lacks_space(folder: &Path, needed: u64) -> Option<String> {
    let (needed, free) = (needed + SPARE, crate::workbench::disk_usage::disk(folder)?.free);
    (free < needed)
        .then(|| format!("There is not enough disk space: {} MB are needed and {} MB are free", needed / 1_000_000, free / 1_000_000))
}

/// The site of an address, for messages.
pub fn host(url: &str) -> &str {
    url.split_once("://").map_or(url, |(_, rest)| rest).split(['/', '?']).next().unwrap_or(url)
}

/// What went wrong with a request, without its address, which can hold a key.
pub fn why(error: &Error) -> String {
    match error.url().and_then(|url| url.host_str()) {
        Some(host) => format!("{} ({host})", what(error)),
        None => what(error).into(),
    }
}

/// [`why`], without the site.
pub fn what(error: &Error) -> &'static str {
    if error.is_timeout() {
        "The connection timed out"
    } else if error.is_connect() {
        "The connection failed"
    } else {
        "The connection ended early"
    }
}

async fn receive(source: &impl Source, wanted: &File<'_>, part: &Path, progress: impl Fn(u64)) -> Result<(), String> {
    let mut file = tokio::fs::OpenOptions::new().create(true).truncate(false).write(true).open(part).await.map_err(|error| error.to_string())?;
    let mut have = file.seek(SeekFrom::End(0)).await.map_err(|error| error.to_string())?;
    let mut tries = 0;
    loop {
        if have > wanted.bytes {
            file.set_len(0).await.map_err(|error| error.to_string())?;
            have = file.seek(SeekFrom::Start(0)).await.map_err(|error| error.to_string())?;
        }
        if have == wanted.bytes && have > 0 {
            return file.sync_all().await.map_err(|error| error.to_string());
        }
        let begun = have;
        let failed = match attempt(source, wanted, &mut file, &mut have, &progress).await {
            Ok(()) if have == wanted.bytes => continue,
            Ok(()) => String::from("The connection ended early"),
            Err(Broken::Connection(why)) => why,
            Err(Broken::Disk(why)) => return Err(why),
        };
        tries = if have > begun { 0 } else { tries + 1 };
        if tries >= TRIES {
            return Err(failed);
        }
        if tries > 0 {
            tokio::time::sleep(Duration::from_secs(1 << tries)).await;
        }
    }
}

enum Broken {
    Connection(String),
    Disk(String),
}

async fn attempt(source: &impl Source, wanted: &File<'_>, file: &mut tokio::fs::File, have: &mut u64, progress: &impl Fn(u64)) -> Result<(), Broken> {
    let disk = |error: std::io::Error| Broken::Disk(error.to_string());
    let mut request = source.get(wanted.url);
    if *have > 0 {
        request = request.header("Range", format!("bytes={have}-"));
    }
    let answer = request.send().await.map_err(|error| Broken::Connection(source.why(&error)))?;
    match answer.status().as_u16() {
        206 if *have > 0 => {}
        200 | 416 => {
            file.set_len(0).await.map_err(disk)?;
            *have = file.seek(SeekFrom::Start(0)).await.map_err(disk)?;
            if answer.status().as_u16() == 416 {
                return Err(Broken::Connection("The server refused to continue the file".into()));
            }
        }
        status => return Err(Broken::Connection(format!("{} answered {status}", host(wanted.url)))),
    }
    let mut body = answer.bytes_stream();
    while let Some(piece) = body.next().await {
        let piece = piece.map_err(|error| Broken::Connection(source.why(&error)))?;
        file.write_all(&piece).await.map_err(disk)?;
        *have += piece.len() as u64;
        progress((*have).min(wanted.bytes));
        if *have > wanted.bytes {
            return Err(Broken::Disk("The file is longer than it should be".into()));
        }
    }
    file.flush().await.map_err(disk)
}

fn checksum(file: &Path) -> Result<String, String> {
    let mut hash = Sha256::new();
    let mut file = std::fs::File::open(file).map_err(|error| error.to_string())?;
    std::io::copy(&mut file, &mut hash).map_err(|error| error.to_string())?;
    Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}
