//! Bytes of a video's streams, from whichever of its servers answers.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use futures::stream::{FuturesUnordered, StreamExt};
use futures::FutureExt;
use reqwest::header::RANGE;

use super::index::{self, Piece, Place};
use super::sources::{Found, Track, Trouble};
use super::{web, Sift};
use crate::download::host;

/// How long a server has to answer before the next one is asked as well.
const PATIENCE: Duration = Duration::from_millis(1500);

/// How often each server failed or was slower than another since it last was
/// the quicker one.
#[derive(Default)]
pub struct Servers(Mutex<BTreeMap<String, u32>>);

impl Servers {
    /// The addresses of `track`, those of the better servers first.
    fn order<'a>(&self, track: &'a Track) -> Vec<&'a str> {
        let known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut urls: Vec<&str> = track.urls.iter().map(String::as_str).collect();
        urls.sort_by_key(|url| known.get(host(url)).copied().unwrap_or_default());
        urls
    }

    pub fn good(&self, url: &str) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).remove(host(url));
    }

    pub fn bad(&self, url: &str) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner).entry(host(url).into()).or_default() += 1;
    }
}

/// An answer, and the address that gave it.
pub struct Opened {
    pub answer: reqwest::Response,
    pub url: String,
}

async fn ask(sift: &Sift, found: &Found, url: &str, first: u64, last: u64) -> Result<reqwest::Response, Trouble> {
    let mut request = sift.web.get(url).header(RANGE, format!("bytes={first}-{last}"));
    for (name, value) in &found.headers {
        request = request.header(name, value);
    }
    let answer = request.send().await.map_err(|error| Trouble::Offline(web::why(&error)))?;
    let said = || format!("{} answered {}", host(url), answer.status());
    match answer.status().as_u16() {
        206 => Ok(answer),
        200 if first == 0 => Ok(answer),
        403 | 404 | 410 => Err(Trouble::Refused(said())),
        _ => Err(Trouble::Video(said())),
    }
}

/// Ask the servers of `track` for a range of its file. The first that answers
/// is used, and the next is asked when one refuses or is slow.
pub async fn open(sift: &Sift, found: &Found, track: &Track, first: u64, last: u64) -> Result<Opened, Trouble> {
    let mut left = sift.servers.order(track).into_iter();
    let several = track.urls.len() > 1;
    let mut why = Trouble::Video("This video has no stream".into());
    let mut asked = Vec::new();
    let mut answers = FuturesUnordered::new();
    loop {
        if let Some(url) = left.next() {
            asked.push(url);
            answers.push(async move { (url, ask(sift, found, url, first, last).await) }.boxed());
        }
        let answer = tokio::select! {
            answer = answers.next() => answer,
            () = tokio::time::sleep(PATIENCE), if left.len() > 0 => continue,
        };
        let Some((url, answer)) = answer else { return Err(why) };
        match answer {
            Ok(answer) => {
                if several {
                    asked.iter().filter(|other| **other != url).for_each(|other| sift.servers.bad(other));
                    sift.servers.good(url);
                }
                return Ok(Opened { answer, url: url.into() });
            }
            // A new link helps against a refusal, and against nothing else.
            Err(_) if matches!(why, Trouble::Refused(_)) => {}
            Err(trouble) => why = trouble,
        }
    }
}

pub async fn bytes(sift: &Sift, found: &Found, track: &Track, first: u64, last: u64) -> Result<Bytes, Trouble> {
    let wanted = (last - first + 1) as usize;
    let whole = open(sift, found, track, first, last).await?.answer.bytes().await.map_err(|error| Trouble::Offline(web::why(&error)))?;
    Ok(whole.slice(..whole.len().min(wanted)))
}

/// Where the initialisation and the index of `track` are.
pub async fn place<'a>(sift: &Sift, found: &Found, track: &'a Track) -> Result<&'a Place, Trouble> {
    track.place.get_or_try_init(|| async {
        let head = bytes(sift, found, track, 0, index::HEAD as u64 - 1).await?;
        index::place(&head).ok_or_else(|| Trouble::Video("Couldn't read the index of this stream".into()))
    }).await
}

/// The pieces of `track`, or `None` when its index names none.
pub async fn pieces<'a>(sift: &Sift, found: &Found, track: &'a Track) -> Result<Option<&'a [Piece]>, Trouble> {
    let place = place(sift, found, track).await?;
    let pieces = track.pieces.get_or_try_init(|| async {
        Ok(index::pieces(&bytes(sift, found, track, place.first, place.last).await?, place.last + 1))
    }).await?;
    Ok(pieces.as_deref())
}

/// How much is asked for at once.
pub const RANGE_BYTES: u64 = 4 << 20;

/// Save the whole file of `track`.
pub async fn save(sift: &Sift, found: &Found, track: &Track, file: &std::path::Path) -> Result<(), Trouble> {
    use tokio::io::AsyncWriteExt;
    let trouble = |error: std::io::Error| Trouble::Video(format!("{} could not be written: {error}", file.display()));
    let mut out = tokio::fs::File::create(file).await.map_err(trouble)?;
    let mut at = 0;
    loop {
        let mut answer = open(sift, found, track, at, at + RANGE_BYTES - 1).await?.answer;
        let whole = whole_of(&answer).or(track.bytes);
        let before = at;
        while let Some(piece) = answer.chunk().await.map_err(|error| Trouble::Offline(web::why(&error)))? {
            out.write_all(&piece).await.map_err(trouble)?;
            at += piece.len() as u64;
        }
        if at == before || whole.is_none_or(|whole| at >= whole) {
            return out.flush().await.map_err(trouble);
        }
    }
}

/// The size of the whole file, as the answer to a range states it.
pub fn whole_of(answer: &reqwest::Response) -> Option<u64> {
    answer.headers().get(reqwest::header::CONTENT_RANGE)?.to_str().ok()?.rsplit_once('/')?.1.parse().ok()
}
