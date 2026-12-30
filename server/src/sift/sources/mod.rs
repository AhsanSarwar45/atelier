//! The sites videos come from, and what is known of a video after one lookup.

pub mod bilibili;
mod bilibili_page;
pub mod limiter;
pub mod rutube;
pub mod youtube;
pub mod ytdlp;

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::index::{Piece, Place};
use super::playlist::File;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Site {
    YouTube,
    Bilibili,
    RuTube,
}

impl Site {
    pub const ALL: [Site; 3] = [Site::YouTube, Site::Bilibili, Site::RuTube];

    pub fn name(self) -> &'static str {
        match self {
            Site::YouTube => "youtube",
            Site::Bilibili => "bilibili",
            Site::RuTube => "rutube",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Site::YouTube => "YouTube",
            Site::Bilibili => "Bilibili",
            Site::RuTube => "RuTube",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|site| site.name() == name)
    }

    fn prefix(self) -> &'static str {
        match self {
            Site::YouTube => "yt",
            Site::Bilibili => "bl",
            Site::RuTube => "rt",
        }
    }

    /// Sift's ID of a video or a creator that the site calls `own`.
    pub fn id(self, own: &str) -> String {
        format!("{}:{own}", self.prefix())
    }

    /// The site and its own ID for one of Sift's. `None` for anything else,
    /// so an address never gets further than this.
    pub fn of(id: &str) -> Option<(Self, &str)> {
        let (prefix, own) = id.split_once(':')?;
        let plain = (1..=64).contains(&own.len()) && own.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
        Self::ALL.into_iter().find(|site| site.prefix() == prefix).filter(|_| plain).map(|site| (site, own))
    }

    /// The page of a video on its site.
    pub fn page(self, own: &str) -> String {
        match self {
            Site::YouTube => format!("https://www.youtube.com/watch?v={own}"),
            Site::Bilibili => format!("https://www.bilibili.com/video/{own}/"),
            Site::RuTube => format!("https://rutube.ru/video/{own}/"),
        }
    }
}

/// Why a site gave nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The site refuses requests for now.
    Refused(String),
    /// The site answered in a form that Sift does not know.
    Unreadable(String),
    /// There is no connection.
    Offline(String),
    /// This one video cannot be had.
    Video(String),
}

impl Trouble {
    pub fn text(&self) -> &str {
        match self {
            Trouble::Refused(text) | Trouble::Unreadable(text) | Trouble::Offline(text) | Trouble::Video(text) => text,
        }
    }
}

/// A video as a search shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub own: String,
    pub title: String,
    pub channel: String,
    /// The site's own ID of the channel.
    pub creator: Option<String>,
    pub duration: f64,
    pub published: Option<String>,
    pub views: Option<i64>,
    pub thumb: Option<String>,
}

/// Everything one lookup of a video gives.
#[derive(Debug, Default)]
pub struct Found {
    pub row: Row,
    pub description: String,
    pub language: Option<String>,
    /// Named by the uploader: (start, name).
    pub chapters: Vec<(f64, String)>,
    pub captions: Option<Captions>,
    /// Preview images of the whole video, small and many to a sheet.
    pub sheets: Vec<Sheet>,
    /// In the order they play. A video has at least one, unless its streams
    /// couldn't be loaded.
    pub parts: Vec<Part>,
    /// Sent with every request for its streams.
    pub headers: Vec<(String, String)>,
    /// When the stream links stop working.
    pub expires: f64,
    pub looked: f64,
    /// The app that YouTube was asked as.
    pub identity: Option<&'static str>,
    /// The captions that another identity was given, once one was asked.
    pub elsewhere: tokio::sync::OnceCell<Option<Captions>>,
    /// Whether its links give whole files, once that was tried.
    pub whole: tokio::sync::OnceCell<()>,
}

/// The one track of captions that is read.
#[derive(Clone, Debug, PartialEq)]
pub struct Captions {
    /// Where each part begins in the video, and its file.
    pub urls: Vec<(f64, String)>,
    pub language: String,
    pub automatic: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub url: String,
    pub columns: u32,
    pub rows: u32,
    /// The size of one image.
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Default)]
pub struct Part {
    pub start: f64,
    pub seconds: f64,
    pub name: String,
    /// The site's own number of this part.
    pub number: i64,
    pub tracks: Vec<Track>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
}

#[derive(Debug)]
pub struct Track {
    /// The site's own name of it, such as `137`.
    pub id: String,
    pub kind: Kind,
    pub mime: &'static str,
    pub codecs: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub bandwidth: u64,
    pub language: Option<String>,
    /// The same file on several servers. The first is asked first.
    pub urls: Vec<String>,
    pub bytes: Option<u64>,
    /// Where its initialisation and its index are, once that is known.
    pub place: tokio::sync::OnceCell<Place>,
    /// The pieces that the index names, once it was read.
    pub pieces: tokio::sync::OnceCell<Option<Vec<Piece>>>,
    /// For a stream that is one file for each piece: those files, once its
    /// playlist was read. `urls` are those of the playlist then.
    pub files: Option<tokio::sync::OnceCell<Vec<File>>>,
}

impl Track {
    pub fn family(&self) -> &str {
        self.codecs.split('.').next().unwrap_or_default()
    }

    /// Whether it is known where its pieces are, so that it can be played.
    pub fn known(&self) -> bool {
        self.files.as_ref().map_or(self.place.initialized(), tokio::sync::OnceCell::initialized)
    }
}

impl Found {
    pub fn track(&self, part: usize, id: &str) -> Option<&Track> {
        self.parts.get(part.checked_sub(1)?)?.tracks.iter().find(|track| track.id == id)
    }

    /// The smallest video track of a part, for images.
    pub fn smallest(&self, part: usize) -> Option<&Track> {
        self.parts.get(part)?.tracks.iter().filter(|track| track.kind == Kind::Video).min_by_key(|track| (track.height, track.bandwidth))
    }

    pub fn largest(&self, part: usize) -> Option<&Track> {
        self.parts.get(part)?.tracks.iter().filter(|track| track.kind == Kind::Video).max_by_key(|track| track.bandwidth)
    }

    /// The best audio track of a part in a form every program here reads.
    pub fn sound(&self, part: usize) -> Option<&Track> {
        let tracks = || self.parts.get(part).into_iter().flat_map(|part| &part.tracks).filter(|track| track.kind == Kind::Audio);
        tracks().filter(|track| track.mime == "audio/mp4").max_by_key(|track| track.bandwidth).or_else(|| tracks().max_by_key(|track| track.bandwidth))
    }
}

/// `2026-12-27` from `20261227`.
pub fn day(compact: &str) -> Option<String> {
    (compact.len() == 8 && compact.bytes().all(|byte| byte.is_ascii_digit())).then(|| format!("{}-{}-{}", &compact[..4], &compact[4..6], &compact[6..]))
}

/// The chapters an uploader lists in the description: at least three lines
/// that begin with a time, the first at the start.
pub fn chapters(description: &str, duration: f64) -> Vec<(f64, String)> {
    static CHAPTER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^[\s\-*•(\[]*((?:\d{1,2}:)?\d{1,2}:\d{2})[)\]]?[\s\-–—:|]+(\S.*)$").expect("a valid pattern")
    });
    let mut found: Vec<(f64, String)> = Vec::new();
    for line in CHAPTER.captures_iter(description) {
        let at = line[1].split(':').fold(0.0, |sum, part| sum * 60.0 + part.parse::<f64>().unwrap_or_default());
        if found.last().is_some_and(|(before, _)| at <= *before) || at >= duration {
            continue;
        }
        found.push((at, line[2].trim().chars().take(120).collect()));
    }
    if found.len() >= 3 && found[0].0 == 0.0 { found } else { Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ids_of_a_known_site_are_accepted() {
        assert_eq!(Site::of("yt:dQw4w9WgXcQ"), Some((Site::YouTube, "dQw4w9WgXcQ")));
        assert_eq!(Site::of("bl:BV1xx411c7mD"), Some((Site::Bilibili, "BV1xx411c7mD")));
        assert_eq!(Site::of("rt:72817848dc18941e5282605658ae3655"), Some((Site::RuTube, "72817848dc18941e5282605658ae3655")));
        for wrong in ["yt:", "xx:abc", "abc", "yt:a/b", "yt:..", "yt:https://example.com", "yt:a&b"] {
            assert_eq!(Site::of(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn chapters_are_read_from_a_description() {
        let text = "Links below\n0:00 Start\n(1:30) - The shop\n1:02:03 | The end\n0:10 Not in order";
        let expected = [(0.0, "Start"), (90.0, "The shop"), (3723.0, "The end")].map(|(at, name)| (at, name.to_string()));
        assert_eq!(chapters(text, 4000.0), expected);
        assert!(chapters("0:00 Start\n1:30 End", 4000.0).is_empty());
    }
}
