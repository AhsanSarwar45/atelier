//! The user's own accounts on the video sites. Without them everything works
//! except videos that need a sign-in. An account is a file of cookies that
//! only the user can read. It is never logged, answered or put on a command
//! line.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use axum::extract::Path as Named;
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::routes::{Answer, On, Refused};
use super::sources::Site;
use super::{Sift, What};

/// The largest cookie file taken, in bytes.
const LARGEST: usize = 512 * 1024;
const HEADER: &str = "# Netscape HTTP Cookie File";

/// How an account is given to a site.
pub struct Account {
    file: PathBuf,
    /// The cookies as a request header.
    pub header: String,
}

/// A copy of the cookies for one run of yt-dlp, which writes its cookies back
/// when it ends. It must not bring back an account that was removed.
pub struct Copy(PathBuf);

impl Copy {
    pub fn file(&self) -> &Path {
        &self.0
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Account {
    pub fn copy(&self) -> Result<Copy, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let copy = Copy(self.file.with_extension(format!("{}.copy", NEXT.fetch_add(1, Ordering::Relaxed))));
        let cookies = std::fs::read(&self.file).map_err(|error| format!("The account could not be read: {error}"))?;
        write(&copy.0, &cookies).map_err(|error| format!("The account could not be read: {error}"))?;
        Ok(copy)
    }
}

/// Write a file that only the user can read, from its first byte on.
fn write(file: &Path, data: &[u8]) -> std::io::Result<()> {
    let _ = std::fs::remove_file(file);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(file)?.write_all(data)
}

struct Cookie<'a> {
    line: &'a str,
    name: &'a str,
    value: &'a str,
}

/// The cookies of `site` in a cookie file, or nothing when it is not one.
fn cookies(text: &str, site: Site) -> Option<Vec<Cookie<'_>>> {
    let domain = match site {
        Site::YouTube => "youtube.com",
        Site::Bilibili => "bilibili.com",
    };
    let mut any = false;
    let kept = text.lines().filter_map(|line| {
        let fields: Vec<&str> = line.strip_prefix("#HttpOnly_").unwrap_or(line).split('\t').collect();
        let [host, _, _, _, expires, name, value] = fields[..] else { return None };
        if host.starts_with('#') || expires.trim().parse::<f64>().is_err() && !expires.is_empty() {
            return None;
        }
        any = true;
        let host = host.trim_start_matches('.');
        let own = host == domain || host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.'));
        let sent = !name.is_empty() && format!("{name}{value}").bytes().all(|byte| byte.is_ascii_graphic() && byte != b';');
        (own && sent).then_some(Cookie { line, name, value })
    }).collect();
    any.then_some(kept)
}

/// Whether these are the cookies of somebody who is signed in.
fn signed_in(cookies: &[Cookie], site: Site) -> bool {
    let names: &[&str] = match site {
        Site::YouTube => &["SID", "__Secure-1PSID", "__Secure-3PSID", "SAPISID", "LOGIN_INFO"],
        Site::Bilibili => &["SESSDATA"],
    };
    cookies.iter().any(|cookie| names.contains(&cookie.name) && !cookie.value.is_empty())
}

fn warning(site: Site) -> &'static str {
    match site {
        Site::YouTube => "Accounts used with yt-dlp can be banned, temporarily or permanently. Use a separate account.",
        Site::Bilibili => "Bilibili can restrict an account that a program uses. Use a separate account.",
    }
}

impl Sift {
    fn account_folder(&self) -> PathBuf {
        self.folder.join("accounts")
    }

    fn account_file(&self, site: Site) -> PathBuf {
        self.account_folder().join(format!("{}.txt", site.name()))
    }

    pub fn account(&self, site: Site) -> Option<Account> {
        let file = self.account_file(site);
        let text = std::fs::read_to_string(&file).ok()?;
        let header = cookies(&text, site)?.iter().map(|cookie| format!("{}={}", cookie.name, cookie.value)).collect::<Vec<_>>().join("; ");
        Some(Account { file, header })
    }

    /// Copies that a run left behind when Atelier ended in the middle of it.
    pub fn forget_account_copies(&self) {
        for file in std::fs::read_dir(self.account_folder()).into_iter().flatten().flatten().map(|entry| entry.path()) {
            if file.extension().is_some_and(|extension| extension == "copy") {
                let _ = std::fs::remove_file(file);
            }
        }
    }
}

fn answer(sift: &Sift) -> Answer {
    let sites: Map<String, Value> = Site::ALL.iter().map(|site| {
        (site.name().to_string(), json!({"added": sift.account_file(*site).is_file(), "warning": warning(*site)}))
    }).collect();
    Ok(Json(Value::Object(sites)))
}

fn named(site: &str) -> Result<Site, Refused> {
    Site::named(site).ok_or_else(|| Refused::missing("This site"))
}

pub async fn list(Extension(sift): On) -> Answer {
    answer(&sift)
}

#[derive(Deserialize)]
pub struct Added {
    cookies: String,
}

pub async fn add(Extension(sift): On, Named(site): Named<String>, Json(added): Json<Added>) -> Answer {
    let site = named(&site)?;
    let kept = (added.cookies.len() <= LARGEST).then(|| cookies(&added.cookies, site)).flatten()
        .ok_or_else(|| Refused::bad("This is not a cookie file in the Netscape format"))?;
    if !signed_in(&kept, site) {
        return Err(Refused::bad(format!("The cookie file has no signed-in {} account", site.title())));
    }
    // Only this site's cookies are kept, whatever else the file holds.
    let lines: String = kept.iter().map(|cookie| format!("{}\n", cookie.line)).collect();
    let folder = sift.account_folder();
    std::fs::create_dir_all(&folder).and_then(|()| write(&sift.account_file(site), format!("{HEADER}\n{lines}").as_bytes()))
        .map_err(|error| format!("The account could not be saved: {error}"))?;
    sift.tell(What::Settings);
    answer(&sift)
}

pub async fn remove(Extension(sift): On, Named(site): Named<String>) -> Answer {
    match std::fs::remove_file(sift.account_file(named(&site)?)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!("The account could not be removed: {error}"))?,
        _ => {}
    }
    sift.tell(What::Settings);
    answer(&sift)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_sites_own_cookies_are_kept() {
        let text = "# Netscape HTTP Cookie File\r\n.youtube.com\tTRUE\t/\tTRUE\t0\tSID\ta\r\n#HttpOnly_.www.youtube.com\tTRUE\t/\tTRUE\t1999999999\tLOGIN_INFO\tb\r\n.notyoutube.com\tTRUE\t/\tTRUE\t0\tSID\tc\r\n.bank.com\tTRUE\t/\tTRUE\t0\tSID\td\n";
        let kept = cookies(text, Site::YouTube).unwrap();
        assert_eq!(kept.iter().map(|cookie| cookie.value).collect::<Vec<_>>(), ["a", "b"]);
        assert!(signed_in(&kept, Site::YouTube));
        assert!(!signed_in(&cookies(text, Site::Bilibili).unwrap(), Site::Bilibili));
        assert!(cookies("hello", Site::YouTube).is_none());
    }
}
