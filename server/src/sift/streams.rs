//! Bytes of a video's streams, from whichever of its servers answers.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use futures::stream::{self, FuturesUnordered, Stream, StreamExt, TryStreamExt};
use futures::FutureExt;
use reqwest::header::RANGE;

use super::index::{self, Piece, Place};
use super::playlist::{self, File};
use super::sources::{Found, Kind, Track, Trouble};
use super::{web, Sift};
use crate::download::host;

/// How long a server has to answer before the next one is asked as well.
const PATIENCE: Duration = Duration::from_millis(1500);
/// How long a server may send nothing.
pub const SILENCE: Duration = Duration::from_secs(10);
/// How often a piece is asked for when the connection is lost.
const TRIES: usize = 3;
/// How many pieces are asked for at the same time.
const TOGETHER: usize = 6;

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

/// What is asked for at the addresses of a track.
#[derive(Clone, Copy)]
enum Wanted {
    /// These bytes of its file.
    Range(u64, u64),
    Playlist,
    /// A piece that is a file of its own, by its number, or what starts the decoder.
    Piece(Option<u32>),
}

async fn ask(sift: &Sift, found: &Found, track: &Track, url: &str, wanted: Wanted) -> Result<reqwest::Response, Trouble> {
    let mut request = match wanted {
        Wanted::Range(first, last) => sift.web.get(url).header(RANGE, format!("bytes={first}-{last}")),
        Wanted::Playlist => sift.web.get(url),
        Wanted::Piece(number) => sift.web.get(&playlist::address(url, track.kind, number)),
    };
    for (name, value) in &found.headers {
        request = request.header(name, value);
    }
    let answer = request.send().await.map_err(|error| Trouble::Offline(web::why(&error)))?;
    let said = || format!("{} answered {}", host(url), answer.status());
    match answer.status().as_u16() {
        206 => Ok(answer),
        200 if !matches!(wanted, Wanted::Range(1.., _)) => Ok(answer),
        403 | 404 | 410 => Err(Trouble::Refused(said())),
        _ => Err(Trouble::Video(said())),
    }
}

/// Ask the servers of `track` for a range of its file. The first that answers
/// is used, and the next is asked when one refuses or is slow.
pub async fn open(sift: &Sift, found: &Found, track: &Track, first: u64, last: u64) -> Result<Opened, Trouble> {
    from_any(sift, found, track, Wanted::Range(first, last)).await
}

async fn from_any(sift: &Sift, found: &Found, track: &Track, wanted: Wanted) -> Result<Opened, Trouble> {
    let mut left = sift.servers.order(track).into_iter();
    let several = track.urls.len() > 1;
    let mut why = Trouble::Video("This video has no stream".into());
    let mut asked = Vec::new();
    let mut answers = FuturesUnordered::new();
    loop {
        if let Some(url) = left.next() {
            asked.push(url);
            answers.push(async move { (url, ask(sift, found, track, url, wanted).await) }.boxed());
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
            // A new link helps against a refusal, another try against a lost
            // connection, and nothing against the rest.
            Err(trouble) if hope(&trouble) >= hope(&why) => why = trouble,
            Err(_) => {}
        }
    }
}

fn hope(trouble: &Trouble) -> u8 {
    match trouble {
        Trouble::Refused(_) => 2,
        Trouble::Offline(_) => 1,
        _ => 0,
    }
}

pub async fn bytes(sift: &Sift, found: &Found, track: &Track, first: u64, last: u64) -> Result<Bytes, Trouble> {
    let wanted = (last - first + 1) as usize;
    let whole = open(sift, found, track, first, last).await?.answer.bytes().await.map_err(|error| Trouble::Offline(web::why(&error)))?;
    Ok(whole.slice(..whole.len().min(wanted)))
}

/// All of a small file, asked for again when the connection is lost.
async fn whole(sift: &Sift, found: &Found, track: &Track, wanted: Wanted) -> Result<Vec<u8>, Trouble> {
    let mut left = TRIES;
    loop {
        left -= 1;
        let once = async {
            let Opened { mut answer, url } = from_any(sift, found, track, wanted).await?;
            let mut bytes = Vec::new();
            loop {
                let why = match tokio::time::timeout(SILENCE, answer.chunk()).await {
                    Ok(Ok(Some(more))) => {
                        bytes.extend_from_slice(&more);
                        continue;
                    }
                    Ok(Ok(None)) => return Ok(bytes),
                    Ok(Err(error)) => web::why(&error),
                    Err(_) => "The connection timed out".into(),
                };
                sift.servers.bad(&url);
                return Err(Trouble::Offline(why));
            }
        };
        match once.await {
            Err(Trouble::Offline(_)) if left > 0 => tokio::time::sleep(Duration::from_millis(500)).await,
            other => return other,
        }
    }
}

/// Where the initialisation and the index of `track` are.
async fn place<'a>(sift: &Sift, found: &Found, track: &'a Track) -> Result<&'a Place, Trouble> {
    track.place.get_or_try_init(|| async {
        let head = bytes(sift, found, track, 0, index::HEAD as u64 - 1).await?;
        index::place(&head).ok_or_else(|| Trouble::Video("Couldn't read the index of this stream".into()))
    }).await
}

/// The pieces of `track`, or `None` when its index names none.
async fn pieces<'a>(sift: &Sift, found: &Found, track: &'a Track) -> Result<Option<&'a [Piece]>, Trouble> {
    let place = place(sift, found, track).await?;
    let pieces = track.pieces.get_or_try_init(|| async {
        Ok(index::pieces(&bytes(sift, found, track, place.first, place.last).await?, place.last + 1))
    }).await?;
    Ok(pieces.as_deref())
}

/// The files of `track`, or `None` when all of it is one file.
async fn files<'a>(sift: &Sift, found: &Found, track: &'a Track) -> Result<Option<&'a [File]>, Trouble> {
    let Some(files) = &track.files else { return Ok(None) };
    let files = files.get_or_try_init(|| async {
        let text = whole(sift, found, track, Wanted::Playlist).await?;
        let seconds = found.parts.iter().find(|part| part.tracks.iter().any(|one| std::ptr::eq(one, track))).map_or(0.0, |part| part.seconds);
        playlist::files(&String::from_utf8_lossy(&text), track.kind, seconds).ok_or_else(|| Trouble::Video("Couldn't read the playlist of this stream".into()))
    }).await?;
    Ok(Some(files))
}

/// Find out where the pieces of `track` are, which its manifest says.
pub async fn learn(sift: &Sift, found: &Found, track: &Track) -> Result<(), Trouble> {
    match files(sift, found, track).await? {
        Some(_) => Ok(()),
        None => place(sift, found, track).await.map(drop),
    }
}

/// When each piece of `track` begins and ends, or `None` when it can only be
/// had as a whole.
pub async fn times(sift: &Sift, found: &Found, track: &Track) -> Result<Option<Vec<(f64, f64)>>, Trouble> {
    if let Some(files) = files(sift, found, track).await? {
        return Ok(Some(files.iter().map(|file| (file.start, file.end)).collect()));
    }
    Ok(pieces(sift, found, track).await?.map(|pieces| pieces.iter().map(|piece| (piece.start, piece.end)).collect()))
}

/// Some pieces of a track in a row, with what starts the decoder before them.
pub struct Cut {
    pub bytes: Vec<u8>,
    /// When the first one begins.
    pub start: f64,
}

/// The pieces `first` to `last` of `track`, counted as [`times`] lists them.
pub async fn cut(sift: &Sift, found: &Found, track: &Track, first: usize, last: usize) -> Result<Cut, Trouble> {
    let missing = || Trouble::Video("This part of the stream does not exist".into());
    if let Some(files) = files(sift, found, track).await? {
        let wanted = files.get(first..=last).ok_or_else(missing)?;
        let (mut bytes, got) = tokio::try_join!(whole(sift, found, track, Wanted::Piece(None)), async {
            row(sift, found, track, wanted).try_collect::<Vec<_>>().await
        })?;
        let start = got.first().and_then(|piece| playlist::start(piece)).unwrap_or(wanted[0].start);
        got.iter().for_each(|piece| bytes.extend_from_slice(playlist::content(piece).unwrap_or(piece)));
        return Ok(Cut { bytes, start });
    }
    let init = place(sift, found, track).await?.init;
    let pieces = pieces(sift, found, track).await?.unwrap_or_default();
    let (first, last) = pieces.get(first).zip(pieces.get(last)).ok_or_else(missing)?;
    let (init, content) = tokio::try_join!(bytes(sift, found, track, 0, init - 1), bytes(sift, found, track, first.first, last.last))?;
    Ok(Cut { bytes: [init, content].concat(), start: first.start })
}

/// Files of `track` in their order, a few asked for at a time.
fn row<'a>(sift: &'a Sift, found: &'a Found, track: &'a Track, files: &'a [File]) -> impl Stream<Item = Result<Vec<u8>, Trouble>> + 'a {
    stream::iter(files).map(move |file| piece(sift, found, track, Some(file.number))).buffered(TOGETHER).boxed()
}

async fn piece(sift: &Sift, found: &Found, track: &Track, number: Option<u32>) -> Result<Vec<u8>, Trouble> {
    let mut bytes = whole(sift, found, track, Wanted::Piece(number)).await?;
    if track.kind == Kind::Video && number.is_some() {
        playlist::correct(&mut bytes);
    }
    Ok(bytes)
}

/// One of the files of `track`, counted as its manifest does, or what starts
/// the decoder. `None` when there is no such file.
pub async fn file(sift: &Sift, found: &Found, track: &Track, at: Option<usize>) -> Result<Option<Vec<u8>>, Trouble> {
    let Some(files) = files(sift, found, track).await? else { return Ok(None) };
    let number = match at {
        Some(at) => match files.get(at) {
            Some(file) => Some(file.number),
            None => return Ok(None),
        },
        None => None,
    };
    piece(sift, found, track, number).await.map(Some)
}

/// How much is asked for at once.
pub const RANGE_BYTES: u64 = 4 << 20;

/// Save the whole file of `track`.
pub async fn save(sift: &Sift, found: &Found, track: &Track, file: &std::path::Path) -> Result<(), Trouble> {
    use tokio::io::AsyncWriteExt;
    let trouble = |error: std::io::Error| Trouble::Video(format!("{} could not be written: {error}", file.display()));
    let mut out = tokio::fs::File::create(file).await.map_err(trouble)?;
    if let Some(files) = files(sift, found, track).await? {
        out.write_all(&piece(sift, found, track, None).await?).await.map_err(trouble)?;
        let mut pieces = row(sift, found, track, files);
        while let Some(piece) = pieces.try_next().await? {
            out.write_all(playlist::content(&piece).unwrap_or(&piece)).await.map_err(trouble)?;
        }
        return out.flush().await.map_err(trouble);
    }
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
