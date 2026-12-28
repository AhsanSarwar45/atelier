//! The programs and models Sift needs. Nothing of them comes with Atelier:
//! they are downloaded when Sift is enabled, each checked against its
//! checksum before it is used.

use std::collections::{BTreeMap, BTreeSet};
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{watch, Notify};

use super::web::{self, Web};
use super::{process, What};

/// What Atelier was tested with: the exact files, their sizes and checksums.
const LIST: &str = include_str!("downloads.json");
const RECORD: &str = "installed.json";
/// How long a failed download waits before it is tried again by itself.
const AGAIN: Duration = Duration::from_secs(1800);
/// How many times in a row a connection may give nothing.
const TRIES: u32 = 5;
/// What stays free on the disk.
const SPARE: u64 = 500_000_000;

pub const YT_DLP: &str = "yt-dlp";
pub const QUICKJS: &str = "quickjs";
pub const SPEECH: &str = "atelier-speech";

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Item {
    pub id: String,
    pub version: Option<String>,
    path: Option<String>,
    pub url: String,
    pub sha256: String,
    pub bytes: u64,
    pub unpacked: u64,
}

impl Item {
    /// A program that is one file and not in the list, such as a newer version.
    pub fn program_of(id: &str, version: &str, url: &str, sha256: &str, bytes: u64) -> Self {
        Self { id: id.into(), version: Some(version.into()), path: None, url: url.into(), sha256: sha256.into(), bytes, unpacked: bytes }
    }

    fn program(&self) -> bool {
        [YT_DLP, QUICKJS, SPEECH].contains(&self.id.as_str())
    }

    fn file(&self) -> &str {
        self.path.as_deref().or_else(|| self.url.rsplit('/').next()).unwrap_or(&self.id)
    }

    /// Where it is kept in Sift's folder. A program has a folder for each
    /// version, so the one in use stays until the next one works.
    pub fn place(&self) -> String {
        let version = self.version.as_deref().unwrap_or_else(|| self.sha256.get(..12).unwrap_or("local"));
        match self.program() {
            true => format!("tools/{}/{version}/{}", self.id, self.file()),
            false => format!("models/{}/{}", self.id, self.file()),
        }
    }

    /// The speech program of a build that was never released: the one built
    /// from `speech/`.
    fn local(&self) -> Option<PathBuf> {
        (self.id == SPEECH && self.sha256.is_empty())
            .then(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../speech/target/release/atelier-speech"))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Record {
    /// Every finished file by its place, with its checksum and size.
    files: BTreeMap<String, (String, u64)>,
    /// The place of each program in use.
    programs: BTreeMap<String, String>,
    yt_dlp: Option<String>,
}

#[derive(Clone, Debug)]
enum State {
    Downloading { item: String, done: u64, total: u64 },
    Ready,
    Failed { item: String, reason: String },
}

pub struct Downloads {
    folder: PathBuf,
    record: Mutex<Record>,
    state: Mutex<State>,
    ready: watch::Sender<BTreeSet<String>>,
    again: Notify,
}

fn locked<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The files of this version. A test's server has a list of its own.
pub async fn list(web: &Web) -> Result<Vec<Item>, String> {
    let text = match web::test_server() {
        Some(server) => web.text(&format!("{server}/downloads.json")).await?,
        None => LIST.replace("{VERSION}", env!("CARGO_PKG_VERSION")),
    };
    serde_json::from_str(&text).map_err(|error| format!("Couldn't read the list of downloads: {error}"))
}

/// What is still to be downloaded into `folder`, for the settings.
pub fn size(list: &[Item], folder: &Path) -> Value {
    let record = read_record(folder);
    let missing: Vec<_> = list.iter().filter(|item| item.local().is_none() && !record.has(folder, item)).collect();
    let mut items: Vec<(&str, u64)> = Vec::new();
    for item in &missing {
        match items.iter_mut().find(|(id, _)| *id == item.id) {
            Some((_, bytes)) => *bytes += item.bytes,
            None => items.push((&item.id, item.bytes)),
        }
    }
    json!({
        "bytes": missing.iter().map(|item| item.bytes).sum::<u64>(),
        "disk": missing.iter().map(|item| item.unpacked.max(item.bytes)).sum::<u64>(),
        "items": items.iter().map(|(id, bytes)| json!({"id": id, "bytes": bytes})).collect::<Vec<_>>(),
    })
}

fn read_record(folder: &Path) -> Record {
    std::fs::read(folder.join(RECORD)).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
}

impl Record {
    fn has(&self, folder: &Path, item: &Item) -> bool {
        // yt-dlp updates itself apart from Atelier, so any version of it will do.
        if item.id == YT_DLP {
            return self.programs.get(YT_DLP).is_some_and(|place| folder.join(place).is_file());
        }
        let place = item.place();
        self.files.get(&place).is_some_and(|(sum, _)| *sum == item.sha256)
            && folder.join(place).metadata().is_ok_and(|file| file.len() == item.bytes)
    }
}

impl Downloads {
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: folder.to_path_buf(),
            record: Mutex::new(read_record(folder)),
            state: Mutex::new(State::Downloading { item: YT_DLP.into(), done: 0, total: 0 }),
            ready: watch::Sender::new(BTreeSet::new()),
            again: Notify::new(),
        }
    }

    /// Where a program or model is, once it can be used.
    pub fn place(&self, id: &str) -> Option<PathBuf> {
        if !self.ready.borrow().contains(id) {
            return None;
        }
        if let Some(place) = locked(&self.record).programs.get(id) {
            return Some(self.folder.join(place));
        }
        if id == SPEECH {
            return Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../speech/target/release/atelier-speech"));
        }
        Some(self.folder.join("models").join(id))
    }

    pub fn models(&self) -> PathBuf {
        self.folder.join("models")
    }

    /// Wait until all of `ids` can be used.
    pub async fn wait(&self, ids: &[&str]) {
        let mut ready = self.ready.subscribe();
        let _ = ready.wait_for(|ready| ids.iter().all(|id| ready.contains(*id))).await;
    }

    pub fn has(&self, ids: &[&str]) -> bool {
        let ready = self.ready.borrow();
        ids.iter().all(|id| ready.contains(*id))
    }

    pub fn yt_dlp_version(&self) -> Option<String> {
        locked(&self.record).yt_dlp.clone()
    }

    pub fn try_again(&self) {
        self.again.notify_waiters();
    }

    /// What the pages show.
    pub fn status(&self) -> Value {
        match locked(&self.state).clone() {
            State::Downloading { item, done, total } => json!({"state": "downloading", "item": item, "bytes": done, "total": total,
                "percent": if total == 0 { 0 } else { done * 100 / total }, "missing": []}),
            State::Failed { item, reason } => json!({"state": "failed", "item": item, "reason": reason, "missing": []}),
            State::Ready => {
                let mut missing = Vec::new();
                if process::installed("ffmpeg").is_none() {
                    missing.push(json!({"name": "ffmpeg", "without": "Speech recognition, English audio, the ratings of visuals and sound"}));
                }
                if !self.has(&[SPEECH]) {
                    missing.push(json!({"name": SPEECH, "without": "Speech recognition, English audio, the rating of sound effects"}));
                }
                json!({"state": if missing.is_empty() { "ready" } else { "needs" }, "missing": missing})
            }
        }
    }

    /// Get everything that is missing, and try again when something failed.
    pub async fn run(&self, web: &Web, changed: impl Fn(What)) {
        loop {
            let again = self.again.notified();
            let failed = match list(web).await {
                Ok(list) => self.pass(web, &list, &changed).await,
                Err(reason) => Some((String::from("downloads"), reason)),
            };
            let Some((item, reason)) = failed else {
                *locked(&self.state) = State::Ready;
                changed(What::Status);
                return;
            };
            tracing::warn!("Sift: {item} could not be downloaded: {reason}");
            *locked(&self.state) = State::Failed { item, reason };
            changed(What::Status);
            let _ = tokio::time::timeout(AGAIN, again).await;
        }
    }

    /// Go through the list once. One wrong file does not keep the others from
    /// being downloaded.
    async fn pass(&self, web: &Web, list: &[Item], changed: &impl Fn(What)) -> Option<(String, String)> {
        let record = locked(&self.record).clone();
        let missing: Vec<_> = list.iter().filter(|item| item.local().is_none() && !record.has(&self.folder, item)).collect();
        let total = missing.iter().map(|item| item.bytes).sum();
        let mut ids: Vec<&str> = Vec::new();
        for item in list {
            if !ids.contains(&item.id.as_str()) {
                ids.push(&item.id);
            }
        }
        let full = self.lacks_space(&missing);
        let (mut done, mut failed) = (0, None);
        for id in ids {
            let mut whole = true;
            for item in list.iter().filter(|item| item.id == id) {
                if let Some(local) = item.local() {
                    whole &= local.is_file();
                    continue;
                }
                if !missing.contains(&item) {
                    continue;
                }
                if let Some(reason) = &full {
                    whole = false;
                    failed.get_or_insert(("disk".into(), reason.clone()));
                    continue;
                }
                let progress = |bytes| {
                    *locked(&self.state) = State::Downloading { item: id.to_string(), done: done + bytes, total };
                    changed(What::Status);
                };
                progress(0);
                match self.fetch(web, item, progress).await {
                    Ok(()) => done += item.bytes,
                    Err(reason) => {
                        whole = false;
                        failed.get_or_insert((id.to_string(), reason));
                    }
                }
            }
            if whole {
                self.ready.send_modify(|ready| {
                    ready.insert(id.to_string());
                });
                changed(What::Status);
            }
        }
        failed
    }

    /// Why the disk cannot hold the `missing` files.
    fn lacks_space(&self, missing: &[&Item]) -> Option<String> {
        let needed = missing.iter().map(|item| item.unpacked.max(item.bytes)).sum::<u64>() + SPARE;
        let free = crate::workbench::disk_usage::disk(&self.folder)?.free;
        (!missing.is_empty() && free < needed)
            .then(|| format!("There is not enough disk space: {} MB are needed and {} MB are free", needed / 1_000_000, free / 1_000_000))
    }

    /// Download one file and use it.
    async fn fetch(&self, web: &Web, item: &Item, progress: impl Fn(u64)) -> Result<(), String> {
        self.get(web, item, progress).await?;
        self.adopt(item)
    }

    /// Download one file and check it, without using it yet.
    pub async fn get(&self, web: &Web, item: &Item, progress: impl Fn(u64)) -> Result<PathBuf, String> {
        let to = self.folder.join(item.place());
        if locked(&self.record).files.get(&item.place()).is_some_and(|(sum, _)| *sum == item.sha256) && to.is_file() {
            return Ok(to);
        }
        let folder = to.parent().ok_or("The file has no folder")?;
        tokio::fs::create_dir_all(folder).await.map_err(|error| error.to_string())?;
        let part = folder.join(format!("{}.part", item.file()));
        receive(web, item, &part, progress).await?;
        let sum = tokio::task::spawn_blocking({
            let part = part.clone();
            move || checksum(&part)
        }).await.map_err(|error| error.to_string())??;
        if sum != item.sha256 {
            let _ = tokio::fs::remove_file(&part).await;
            return Err("The checksum of the file is wrong".into());
        }
        #[cfg(unix)]
        if item.program() {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755)).map_err(|error| error.to_string())?;
        }
        tokio::fs::rename(&part, &to).await.map_err(|error| error.to_string())?;
        let mut record = locked(&self.record);
        record.files.insert(item.place(), (item.sha256.clone(), item.bytes));
        self.write(&record)?;
        Ok(to)
    }

    /// Use the downloaded `item` from now on, and remove what it replaces. Of
    /// yt-dlp the earlier version stays.
    pub fn adopt(&self, item: &Item) -> Result<(), String> {
        if !item.program() {
            return Ok(());
        }
        let mut record = locked(&self.record);
        let before = record.programs.insert(item.id.clone(), item.place());
        if item.id == YT_DLP {
            record.yt_dlp = item.version.clone();
        }
        let keep = [Some(item.place()), before.filter(|_| item.id == YT_DLP)];
        let folder = format!("tools/{}/", item.id);
        let old: Vec<String> = record.files.keys().filter(|place| place.starts_with(&folder) && !keep.iter().flatten().any(|kept| kept == *place)).cloned().collect();
        for place in old {
            record.files.remove(&place);
            if let Some(folder) = self.folder.join(&place).parent() {
                let _ = std::fs::remove_dir_all(folder);
            }
        }
        self.write(&record)
    }

    fn write(&self, record: &Record) -> Result<(), String> {
        let text = serde_json::to_vec(record).map_err(|error| error.to_string())?;
        let next = self.folder.join("installed.json.part");
        std::fs::write(&next, text).and_then(|()| std::fs::rename(&next, self.folder.join(RECORD))).map_err(|error| error.to_string())
    }
}

/// Download `item` to `part`, from where an earlier attempt ended.
async fn receive(web: &Web, item: &Item, part: &Path, progress: impl Fn(u64)) -> Result<(), String> {
    let mut file = tokio::fs::OpenOptions::new().create(true).truncate(false).write(true).open(part).await.map_err(|error| error.to_string())?;
    let mut have = file.seek(SeekFrom::End(0)).await.map_err(|error| error.to_string())?;
    let mut tries = 0;
    loop {
        if have > item.bytes {
            file.set_len(0).await.map_err(|error| error.to_string())?;
            have = file.seek(SeekFrom::Start(0)).await.map_err(|error| error.to_string())?;
        }
        if have == item.bytes && have > 0 {
            return file.sync_all().await.map_err(|error| error.to_string());
        }
        let begun = have;
        let failed = match attempt(web, item, &mut file, &mut have, &progress).await {
            Ok(()) if have == item.bytes => continue,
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

async fn attempt(web: &Web, item: &Item, file: &mut tokio::fs::File, have: &mut u64, progress: &impl Fn(u64)) -> Result<(), Broken> {
    let disk = |error: std::io::Error| Broken::Disk(error.to_string());
    let mut request = web.get(&item.url);
    if *have > 0 {
        request = request.header("Range", format!("bytes={have}-"));
    }
    let answer = request.send().await.map_err(|error| Broken::Connection(web::why(&error)))?;
    match answer.status().as_u16() {
        206 if *have > 0 => {}
        200 | 416 => {
            file.set_len(0).await.map_err(disk)?;
            *have = file.seek(SeekFrom::Start(0)).await.map_err(disk)?;
            if answer.status().as_u16() == 416 {
                return Err(Broken::Connection("The server refused to continue the file".into()));
            }
        }
        status => return Err(Broken::Connection(format!("{} answered {status}", web::host(&item.url)))),
    }
    let mut body = answer.bytes_stream();
    while let Some(piece) = body.next().await {
        let piece = piece.map_err(|error| Broken::Connection(web::why(&error)))?;
        file.write_all(&piece).await.map_err(disk)?;
        *have += piece.len() as u64;
        progress((*have).min(item.bytes));
        if *have > item.bytes {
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
