//! The user's own accounts on the video sites. Without them everything works
//! except videos that need a sign-in.

use std::path::PathBuf;

use super::sources::Site;
use super::Sift;

/// How an account is given to a site. Never logged or answered.
pub struct Account {
    /// The file of cookies.
    pub file: PathBuf,
    /// The same as a request header.
    pub header: String,
}

impl Sift {
    pub fn account(&self, site: Site) -> Option<Account> {
        let file = self.folder.join("accounts").join(format!("{}.txt", site.name()));
        let header = std::fs::read_to_string(&file).ok()?.lines().filter_map(|line| {
            let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
            let fields: Vec<&str> = line.split('\t').collect();
            (fields.len() >= 7 && !line.starts_with('#')).then(|| format!("{}={}", fields[5], fields[6]))
        }).collect::<Vec<_>>().join("; ");
        Some(Account { file, header })
    }
}
