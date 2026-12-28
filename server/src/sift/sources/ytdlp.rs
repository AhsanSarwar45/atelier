//! yt-dlp: how it is started, what its failures mean, and its updates. It
//! runs on its own copy of quickjs-ng and reads no configuration.

use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use super::limiter::Ask;
use super::{youtube, Site, Trouble};
use crate::sift::downloads::{self, Item, QUICKJS, YT_DLP};
use crate::sift::{process, web, Sift, What};

const RELEASES: &str = "https://api.github.com/repos/yt-dlp/yt-dlp-nightly-builds/releases/latest";
const FILE: &str = "yt-dlp_linux";
/// Looked up when Sift knows no video yet: the first one YouTube ever had.
const KNOWN: &str = "jNQXAC9IVRw";
const DAY: f64 = 86_400.0;

/// What the sites say when they refuse a request and not a video.
const REFUSALS: [&str; 7] = ["you're not a bot", "http error 429", "http error 403", "http error 412", "try again later", "too many requests", "content isn't available, try again"];
const NO_CONNECTION: [&str; 7] = ["name resolution", "name or service not known", "network is unreachable", "connection refused", "no route to host", "failed to resolve", "getaddrinfo failed"];
/// What says that yt-dlp itself no longer understands the site.
const OUTDATED: [&str; 5] = ["unable to extract", "extractorerror", "signature extraction failed", "please report this issue", "nsig extraction failed"];

/// What must be downloaded before yt-dlp runs.
pub const PROGRAMS: [&str; 2] = [YT_DLP, QUICKJS];

/// Run the yt-dlp in use, once it has been downloaded.
pub async fn run(sift: &Sift, args: &[&str], limit: Duration) -> Result<Vec<u8>, Trouble> {
    sift.downloads.wait(&PROGRAMS).await;
    let program = sift.downloads.place(YT_DLP).ok_or_else(|| Trouble::Offline("yt-dlp is not downloaded yet".into()))?;
    run_as(sift, &program, args, limit).await
}

pub async fn run_as(sift: &Sift, program: &Path, args: &[&str], limit: Duration) -> Result<Vec<u8>, Trouble> {
    let mut command = process::command(program);
    command.args(["--ignore-config", "--no-warnings", "--no-remote-components", "--no-js-runtimes"]);
    if let Some(quickjs) = sift.downloads.place(QUICKJS) {
        command.arg("--js-runtimes").arg(format!("quickjs:{}", quickjs.display()));
    }
    command.arg("--cache-dir").arg(sift.folder.join("tools/yt-dlp-cache"));
    command.args(args);
    match process::run(command, None, limit).await {
        Ok(done) if done.status.success() => Ok(done.out),
        Ok(done) => Err(trouble(&done.errors)),
        Err(process::Failed::TimedOut) => Err(Trouble::Offline(format!("The lookup took longer than {} s", limit.as_secs()))),
        Err(failed) => Err(Trouble::Offline(failed.why("yt-dlp"))),
    }
}

/// What a failure of yt-dlp says about the site.
fn trouble(errors: &str) -> Trouble {
    let plain = errors.to_lowercase().replace('’', "'");
    let line = errors.lines().rev().find_map(|line| line.trim().strip_prefix("ERROR:")).or_else(|| errors.lines().last()).unwrap_or("yt-dlp failed").trim();
    // `[youtube] ID: reason` names what the user already sees.
    let line = line.strip_prefix('[').and_then(|rest| rest.split_once("] ")).map_or(line, |(_, rest)| rest);
    let line = line.split_once(": ").filter(|(id, _)| !id.contains(' ')).map_or(line, |(_, rest)| rest);
    let line: String = line.chars().take(300).collect();
    let says = |words: &[&str]| words.iter().any(|word| plain.contains(word));
    match () {
        () if says(&REFUSALS) => Trouble::Refused(line),
        () if says(&NO_CONNECTION) => Trouble::Offline(line),
        () if says(&OUTDATED) => Trouble::Unreadable(line),
        () => Trouble::Video(line),
    }
}

/// The newest yt-dlp.
async fn newest(sift: &Sift) -> Result<Item, String> {
    if web::test_server().is_some() {
        let list = downloads::list(&sift.web).await?;
        return list.into_iter().find(|item| item.id == YT_DLP).ok_or_else(|| "The list has no yt-dlp".into());
    }
    let release: Value = serde_json::from_str(&sift.web.text(RELEASES).await?).map_err(|error| error.to_string())?;
    let version = release["tag_name"].as_str().ok_or("The release has no version")?;
    let file = |name: &str| release["assets"].as_array().into_iter().flatten().find(|asset| asset["name"] == name);
    let program = file(FILE).ok_or("The release has no program for Linux")?;
    let sums = file("SHA2-256SUMS").and_then(|sums| sums["browser_download_url"].as_str()).ok_or("The release has no checksums")?;
    let sums = sift.web.text(sums).await?;
    let sum = sums.lines().find_map(|line| line.split_once("  ").filter(|(_, name)| name.trim() == FILE)).ok_or("The checksums do not name the program")?.0;
    let url = program["browser_download_url"].as_str().ok_or("The release has no address")?;
    let bytes = program["size"].as_u64().ok_or("The release has no size")?;
    Ok(Item::program_of(YT_DLP, version, url, sum, bytes))
}

/// Look for a new yt-dlp once a day, and earlier when the one in use no
/// longer understands YouTube.
pub async fn keep_up_to_date(sift: &Sift) {
    sift.downloads.wait(&PROGRAMS).await;
    let mut bell = sift.bell.subscribe();
    loop {
        let now = sift.clock.now();
        let last: f64 = match sift.store.kept("ytDlp.checked") {
            Ok(Some(last)) => last,
            // The version that was just downloaded is new enough for a day.
            Ok(None) => { let _ = sift.store.keep("ytDlp.checked", &now); now }
            Err(_) => return,
        };
        let outdated = sift.limiter(Site::YouTube).status(now)["state"] == "unreadable";
        let due = last + if outdated { DAY / 24.0 } else { DAY };
        if due > now {
            sift.wait(&mut bell, (due - now).min(DAY / 24.0)).await;
            continue;
        }
        let _ = sift.store.keep("ytDlp.checked", &now);
        if let Err(error) = update(sift).await {
            tracing::warn!("Sift: yt-dlp was not updated: {error}");
        }
    }
}

/// Use the newest yt-dlp if it can look a video up. When YouTube refuses the
/// new one and the one in use alike, that says nothing against the new one.
async fn update(sift: &Sift) -> Result<(), String> {
    let item = newest(sift).await?;
    if item.version == sift.downloads.yt_dlp_version() {
        return Ok(());
    }
    let program = sift.downloads.get(&sift.web, &item, |_| {}).await?;
    let video: Option<String> = sift.store.read(|db| {
        let mut found = db.prepare("SELECT id FROM video WHERE site = 'youtube' AND status = 'scored' ORDER BY scored DESC LIMIT 1")?;
        let mut rows = found.query([])?;
        rows.next()?.map(|row| row.get(0)).transpose()
    })?;
    let video = video.as_deref().and_then(Site::of).map_or(KNOWN, |(_, own)| own).to_string();
    let works = match test(sift, &program, &video).await {
        Ok(()) => true,
        Err(Trouble::Refused(_)) => match sift.downloads.place(YT_DLP) {
            Some(current) => matches!(test(sift, &current, &video).await, Err(Trouble::Refused(_))),
            None => true,
        },
        Err(trouble) => return Err(format!("version {} could not look a video up: {}", item.version.as_deref().unwrap_or("?"), trouble.text())),
    };
    if works {
        sift.downloads.adopt(&item)?;
        sift.tell(What::Status);
    }
    Ok(())
}

async fn test(sift: &Sift, program: &Path, video: &str) -> Result<(), Trouble> {
    sift.limiter(Site::YouTube).also(&sift.clock, &sift.store, Ask::Lookup);
    youtube::ask(sift, Some(program), video, youtube::IDENTITIES[0], None).await.map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_says_whether_the_site_or_the_video_is_at_fault() {
        assert_eq!(trouble("ERROR: [youtube] abc: Sign in to confirm you’re not a bot. Use --cookies"), Trouble::Refused("Sign in to confirm you’re not a bot. Use --cookies".into()));
        assert_eq!(trouble("ERROR: [youtube] abc: Private video"), Trouble::Video("Private video".into()));
        assert!(matches!(trouble("ERROR: [youtube] abc: Failed to resolve 'www.youtube.com'"), Trouble::Offline(_)));
        assert!(matches!(trouble("ERROR: [youtube] Unable to extract player version"), Trouble::Unreadable(_)));
    }
}
