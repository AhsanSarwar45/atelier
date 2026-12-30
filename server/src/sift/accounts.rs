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

/// How somebody signs in to a site, and what that risks.
struct SignIn {
    domain: &'static str,
    /// The cookies that only somebody has who is signed in.
    cookies: &'static [&'static str],
    warning: &'static str,
}

impl Site {
    /// `None` for a site whose videos are open to everyone.
    fn sign_in(self) -> Option<SignIn> {
        match self {
            Site::YouTube => Some(SignIn {
                domain: "youtube.com",
                cookies: &["SID", "__Secure-1PSID", "__Secure-3PSID", "SAPISID", "LOGIN_INFO"],
                warning: "Accounts used with yt-dlp can be banned, temporarily or permanently. Use a separate account.",
            }),
            Site::Bilibili => Some(SignIn {
                domain: "bilibili.com",
                cookies: &["SESSDATA"],
                warning: "Bilibili can restrict an account that a program uses. Use a separate account.",
            }),
            Site::RuTube => None,
        }
    }
}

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
        let cookies = std::fs::read(&self.file).map_err(|error| format!("Couldn't read the account: {error}"))?;
        write(&copy.0, &cookies).map_err(|error| format!("Couldn't read the account: {error}"))?;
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

/// The cookies of `domain` in a cookie file, or nothing when it is not one.
fn cookies<'a>(text: &'a str, domain: &str) -> Option<Vec<Cookie<'a>>> {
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
fn signed_in(cookies: &[Cookie], names: &[&str]) -> bool {
    cookies.iter().any(|cookie| names.contains(&cookie.name) && !cookie.value.is_empty())
}

impl Sift {
    fn account_folder(&self) -> PathBuf {
        self.folder.join("accounts")
    }

    fn account_file(&self, site: Site) -> PathBuf {
        self.account_folder().join(format!("{}.txt", site.name()))
    }

    pub fn account(&self, site: Site) -> Option<Account> {
        let sign_in = site.sign_in()?;
        let file = self.account_file(site);
        let text = std::fs::read_to_string(&file).ok()?;
        let header = cookies(&text, sign_in.domain)?.iter().map(|cookie| format!("{}={}", cookie.name, cookie.value)).collect::<Vec<_>>().join("; ");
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
    let sites: Map<String, Value> = Site::ALL.iter().filter_map(|site| {
        Some((site.name().to_string(), json!({"added": sift.account_file(*site).is_file(), "warning": site.sign_in()?.warning})))
    }).collect();
    Ok(Json(Value::Object(sites)))
}

/// The site called `name`, if it has accounts.
fn named(name: &str) -> Result<(Site, SignIn), Refused> {
    Site::named(name).and_then(|site| Some((site, site.sign_in()?))).ok_or_else(|| Refused::missing("This site"))
}

pub async fn list(Extension(sift): On) -> Answer {
    answer(&sift)
}

#[derive(Deserialize)]
pub struct Added {
    cookies: String,
}

pub async fn add(Extension(sift): On, Named(site): Named<String>, Json(added): Json<Added>) -> Answer {
    let (site, sign_in) = named(&site)?;
    let kept = (added.cookies.len() <= LARGEST).then(|| cookies(&added.cookies, sign_in.domain)).flatten()
        .ok_or_else(|| Refused::bad("This is not a cookie file in the Netscape format"))?;
    if !signed_in(&kept, sign_in.cookies) {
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
    match std::fs::remove_file(sift.account_file(named(&site)?.0)) {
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
        let [one, other] = [Site::YouTube, Site::Bilibili].map(|site| site.sign_in().unwrap());
        let kept = cookies(text, one.domain).unwrap();
        assert_eq!(kept.iter().map(|cookie| cookie.value).collect::<Vec<_>>(), ["a", "b"]);
        assert!(signed_in(&kept, one.cookies));
        assert!(!signed_in(&cookies(text, other.domain).unwrap(), other.cookies));
        assert!(cookies("hello", one.domain).is_none());
    }
}
