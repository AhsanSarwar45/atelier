//! A program Atelier downloads for a provider: the exact file its maker
//! publishes, named with its checksum in the adapter's folder. It is
//! downloaded when something is about to run it, and never to answer a
//! question about the provider.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};

use futures::future::{BoxFuture, FutureExt, Shared};
use serde::Deserialize;
use tokio::task::AbortHandle;

use super::Run;
use crate::download;

/// The folder in Atelier's data folder with a folder for each program.
const FOLDER: &str = "programs";

pub struct Managed {
    /// What messages call it.
    pub name: &'static str,
    /// Its folder in [`FOLDER`].
    pub folder: &'static str,
    /// Its own file, and what the names of the files it needs beside it start
    /// with, without the ending of the platform.
    pub file: &'static str,
    /// What those names start with in the package, before the platform.
    pub packaged: &'static str,
    /// The variable that names another file to run instead.
    pub variable: &'static str,
    /// The [`Package`] of every platform, as JSON.
    pub packages: &'static str,
    /// The address where a test lists its own packages.
    pub listed: fn() -> Option<String>,
    /// What every start of it needs. It is given the program's folder.
    pub start: fn(&Path, &mut Run) -> Result<(), String>,
    pub fetching: Fetching,
}

/// The download that runs now. Whoever needs the program meanwhile waits for
/// the same one, and hears of its failure with the others.
pub struct Fetching {
    now: Mutex<Option<(AbortHandle, Fetched)>>,
    done: AtomicU64,
}

type Fetched = Shared<BoxFuture<'static, Result<(), String>>>;

impl Default for Fetching {
    fn default() -> Self {
        Self::new()
    }
}

impl Fetching {
    pub const fn new() -> Self {
        Self { now: Mutex::new(None), done: AtomicU64::new(0) }
    }

    /// The download under way, or the one that `download` starts.
    fn or_start<F: Future<Output = Result<(), String>> + Send + 'static>(&self, download: impl FnOnce() -> F) -> Fetched {
        let mut now = self.now.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, running)) = now.as_ref().filter(|(task, _)| !task.is_finished()) {
            return running.clone();
        }
        let task = tokio::spawn(download());
        let handle = task.abort_handle();
        let fetched = async { task.await.unwrap_or_else(|error| Err(error.to_string())) }.boxed().shared();
        *now = Some((handle, fetched.clone()));
        fetched
    }
}

/// The program as its maker publishes it for one platform: a ZIP file.
#[derive(Deserialize)]
struct Package {
    platform: String,
    version: String,
    url: String,
    sha256: String,
    bytes: u64,
}

struct Web;

impl download::Source for Web {
    fn get(&self, url: &str) -> reqwest::RequestBuilder {
        static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
        CLIENT.get_or_init(|| download::client(crate::identity::NAME)).get(url)
    }
}

impl Managed {
    /// The program, where it is on this computer already. A file named in the
    /// environment is the only one looked at.
    pub fn installed(&self) -> Option<PathBuf> {
        self.named().or_else(|| Some(self.place().ok()?.join(self.executable()))).filter(|file| crate::routes::runnable(file))
    }

    /// Whether it can run on this computer, or a sentence that says why not.
    pub fn for_this_platform(&self) -> Result<(), String> {
        self.named().map_or_else(|| self.package().map(|_| ()), |_| Ok(()))
    }

    /// Have the program on this computer, downloading it if it is missing.
    /// The download goes on when nobody waits for it any more, and what
    /// arrived of one that ended early is used by the next.
    pub async fn fetch(&'static self) -> Result<(), String> {
        if self.installed().is_some() {
            return Ok(());
        }
        if let Some(named) = self.named() {
            return Err(format!("{} names {}, which is not a program.", self.variable, named.display()));
        }
        let fetched = self.fetching.or_start(|| async {
            // The last one may have ended since.
            if self.installed().is_some() {
                return Ok(());
            }
            self.fetching.done.store(0, Relaxed);
            self.download().await
        });
        fetched.await.map_err(|why| format!("{} could not be downloaded. {}.", self.name, why.trim_end_matches('.')))
    }

    /// What someone who waits for [`Managed::fetch`] is told: what happens,
    /// and how far it is.
    pub fn progress(&self) -> (String, String) {
        let of = |bytes: u64| bytes / 1_000_000;
        let total = self.package().map_or(0, |package| of(package.bytes));
        (format!("Downloading {}", self.name), format!("{} of {total} MB", of(self.fetching.done.load(Relaxed))))
    }

    /// Add what every start of the program needs.
    pub fn prepare(&self, run: &mut Run) -> Result<(), String> {
        (self.start)(&self.root()?, run)
    }

    /// Replace the version an earlier Atelier used, so the next chat does not
    /// wait for the new one.
    pub async fn keep_current(&'static self) {
        let Ok(place) = self.place() else { return };
        if self.named().is_some() || earlier(&place).is_empty() {
            return;
        }
        if let Err(why) = self.fetch().await {
            tracing::warn!("{why}");
            return;
        }
        for folder in earlier(&place) {
            if let Err(error) = std::fs::remove_dir_all(&folder) {
                tracing::warn!("{} could not be removed: {error}", folder.display());
            }
        }
    }

    fn named(&self) -> Option<PathBuf> {
        std::env::var_os(self.variable).filter(|path| !path.is_empty()).map(PathBuf::from)
    }

    fn executable(&self) -> String {
        format!("{}{}", self.file, std::env::consts::EXE_SUFFIX)
    }

    fn root(&self) -> Result<PathBuf, String> {
        Ok(crate::identity::data_dir().ok_or("Atelier's data folder could not be found.")?.join(FOLDER).join(self.folder))
    }

    /// The folder of this version.
    fn place(&self) -> Result<PathBuf, String> {
        Ok(self.root()?.join(VERSIONS).join(self.package()?.version))
    }

    fn package(&self) -> Result<Package, String> {
        self.of_this_platform(self.packages)
    }

    fn of_this_platform(&self, list: &str) -> Result<Package, String> {
        let here = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        let packages: Vec<Package> = serde_json::from_str(list).map_err(|error| format!("Couldn't read the list of downloads: {error}"))?;
        packages.into_iter().find(|package| package.platform == here).ok_or_else(|| format!("{} is not available for {here}.", self.name))
    }

    async fn download(&self) -> Result<(), String> {
        let place = self.place()?;
        let package = match (self.listed)() {
            None => self.package()?,
            Some(address) => {
                let answer = download::Source::get(&Web, &address).send().await.map_err(|error| download::why(&error))?;
                self.of_this_platform(&answer.text().await.map_err(|error| download::why(&error))?)?
            }
        };
        let said = |error: std::io::Error| error.to_string();
        tokio::fs::create_dir_all(&place).await.map_err(said)?;
        // The package, what it unpacks to and what the program unpacks itself.
        if let Some(full) = download::lacks_space(&place, package.bytes * 4) {
            return Err(full);
        }
        let part = place.join("package.part");
        let wanted = download::File { url: &package.url, sha256: &package.sha256, bytes: package.bytes };
        download::fetch(&Web, &wanted, &part, |bytes| self.fetching.done.store(bytes, Relaxed)).await?;
        let (file, packaged) = (self.file, self.packaged);
        tokio::task::spawn_blocking(move || {
            unpack(&part, &place, packaged, file)?;
            std::fs::remove_file(&part).map_err(|error| error.to_string())
        }).await.map_err(|error| error.to_string())?
    }
}

/// The folder in a program's folder with a folder for each version.
const VERSIONS: &str = "versions";

/// The folders of other versions beside `place`.
fn earlier(place: &Path) -> Vec<PathBuf> {
    let beside = place.parent().and_then(|versions| std::fs::read_dir(versions).ok());
    beside.into_iter().flatten().flatten().map(|entry| entry.path()).filter(|folder| folder != place && folder.is_dir()).collect()
}

/// Take the program, the files it needs and its licenses out of `package`.
/// The program itself is last: once it is there, the rest is too.
fn unpack(package: &Path, to: &Path, packaged: &str, file: &str) -> Result<(), String> {
    let said = |error: std::io::Error| error.to_string();
    let read = |error: zip::result::ZipError| format!("Couldn't read the package: {error}");
    let mut archive = zip::ZipArchive::new(std::fs::File::open(package).map_err(said)?).map_err(read)?;
    let program = |path: &str| path.rsplit('/').next().filter(|name| name.starts_with(packaged)).map(String::from);
    let stem = archive.file_names().filter_map(program)
        .map(|name| name.strip_suffix(std::env::consts::EXE_SUFFIX).unwrap_or(&name).to_string())
        .min_by_key(String::len)
        .ok_or("The package holds no program")?;
    let own = format!("{file}{}", std::env::consts::EXE_SUFFIX);
    let mut kept: Vec<(String, String)> = archive.file_names()
        .filter_map(|path| match program(path) {
            Some(name) => Some((path.to_string(), name.replacen(&stem, file, 1))),
            None => path.contains("/licenses/").then(|| Some((path.to_string(), path.rsplit('/').next()?.to_string())))?,
        })
        .filter(|(_, name)| !name.is_empty())
        .collect();
    kept.sort_by_key(|(_, name)| *name == own);
    for (path, name) in kept {
        let part = to.join("file.part");
        let mut out = std::fs::File::create(&part).map_err(said)?;
        std::io::copy(&mut archive.by_name(&path).map_err(read)?, &mut out).map_err(said)?;
        #[cfg(unix)]
        out.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(said)?;
        out.sync_all().map_err(said)?;
        drop(out);
        std::fs::rename(&part, to.join(name)).map_err(said)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn package(at: &Path, files: &[&str]) -> PathBuf {
        let package = at.join("package.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&package).unwrap());
        for name in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(name.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        package
    }

    #[tokio::test]
    async fn everyone_who_waits_hears_how_the_one_download_ended() {
        let fetching = Fetching::new();
        let (end, ended) = tokio::sync::oneshot::channel::<()>();
        let first = fetching.or_start(|| async { ended.await.map_err(|_| "offline".to_string()) });
        let second = fetching.or_start(|| async { panic!("a second download began") });
        drop(end);
        assert_eq!(tokio::join!(first, second), (Err("offline".into()), Err("offline".into())));
        assert_eq!(fetching.or_start(|| async { Ok(()) }).await, Ok(()), "whoever asks later tries again");
    }

    #[test]
    fn the_program_the_files_beside_it_and_the_licenses_are_unpacked() {
        let folder = tempfile::tempdir().unwrap();
        let suffix = std::env::consts::EXE_SUFFIX;
        let (program, ripgrep) = (format!("m/run/maker-x64{suffix}"), format!("m/run/maker-x64-rg{suffix}"));
        let package = package(folder.path(), &[&ripgrep, &program, "m/__init__.py", "m.info/licenses/LICENSE"]);
        unpack(&package, folder.path(), "maker-", "ours").unwrap();
        let read = |name: &str| std::fs::read_to_string(folder.path().join(name)).unwrap();
        assert_eq!((read(&format!("ours{suffix}")), read(&format!("ours-rg{suffix}"))), (program, ripgrep));
        assert_eq!(read("LICENSE"), "m.info/licenses/LICENSE");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 4, "and nothing else but the package");
    }

    #[test]
    fn a_package_without_the_program_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let package = package(folder.path(), &["m/__init__.py"]);
        assert_eq!(unpack(&package, folder.path(), "maker-", "ours").unwrap_err(), "The package holds no program");
    }
}
