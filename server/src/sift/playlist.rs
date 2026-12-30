//! Streams that a site serves as one file for each piece, named by an HLS
//! playlist, as nginx's VOD module cuts them.
//!
//! The playlist names pieces that hold picture and sound together. The same
//! server also gives each of the two by itself, as MP4 that a browser plays:
//! `segment-7-v1.m4s` is the picture of `segment-7-v1-a1.ts`.

use super::index;
use super::sources::Kind;

/// A piece of a stream that is a file of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct File {
    /// The site's number of it. Where key frames are far apart, some are left out.
    pub number: u32,
    pub start: f64,
    pub end: f64,
}

/// How far the times of a playlist and of the sound may differ, in seconds.
const SLACK: f64 = 0.1;

/// Where the sound of piece `number` begins. The pieces are 4 seconds long,
/// except the first two, with which the video starts faster. Sound can be cut
/// anywhere, so none of its pieces is left out.
fn sound_start(number: u32) -> f64 {
    let before = f64::from(number) - 1.0;
    if number < 3 { 2.0 * before } else { 4.0 * (before - 1.0) }
}

/// The pieces of `kind` that a playlist stands for, of a video that is
/// `seconds` long. `None` when it has a form that is not known.
pub fn files(playlist: &str, kind: Kind, seconds: f64) -> Option<Vec<File>> {
    let lines = || playlist.lines().map(str::trim);
    let encrypted = |line: &str| line.starts_with("#EXT-X-KEY") && !line.contains("METHOD=NONE");
    if !lines().any(|line| line == "#EXT-X-ENDLIST") || lines().any(|line| encrypted(line) || line.starts_with("#EXT-X-DISCONTINUITY")) {
        return None;
    }
    let (mut named, mut length, mut at) = (Vec::new(), None, 0.0);
    for line in lines().filter(|line| !line.is_empty()) {
        if let Some(stated) = line.strip_prefix("#EXTINF:") {
            length = Some(stated.split(',').next()?.parse::<f64>().ok().filter(|length| *length > 0.0)?);
        } else if !line.starts_with('#') {
            let number = line.rsplit('/').next()?.strip_prefix("segment-")?.split('-').next()?.parse().ok()?;
            let end = at + length.take()?;
            named.push(File { number, start: at, end });
            at = end;
        }
    }
    (!named.is_empty() && named.is_sorted_by(|a, b| a.number < b.number)).then_some(())?;
    if kind == Kind::Video {
        return Some(named);
    }
    // The playlist does not tell where the sound is cut, only whether the rule fits it.
    let fits = |file: &File| sound_start(file.number) < file.start + SLACK && file.start < sound_start(file.number + 1) + SLACK;
    named.iter().all(fits).then(|| {
        let starts = (1..).map(|number| (number, sound_start(number))).take_while(|(_, start)| *start < seconds - SLACK);
        starts.map(|(number, start)| File { number, start, end: sound_start(number + 1).min(seconds) }).collect()
    }).filter(|files: &Vec<File>| !files.is_empty())
}

/// The address of a piece, or of what starts the decoder, by the address of
/// its playlist.
pub fn address(playlist: &str, kind: Kind, number: Option<u32>) -> String {
    let base = playlist.split('?').next().unwrap_or(playlist).trim_end_matches(".m3u8");
    let what = if kind == Kind::Video { "v1" } else { "a1" };
    match number {
        Some(number) => format!("{base}/segment-{number}-{what}.m4s"),
        None => format!("{base}/init-{what}.mp4"),
    }
}

/// When the first picture or sound of a piece is shown or heard.
pub fn start(piece: &[u8]) -> Option<f64> {
    let place = index::place(piece)?;
    let index = piece.get(place.first as usize..=place.last as usize)?;
    index::pieces(index, 0)?.first().map(|first| first.start)
}

/// What a decoder needs of a piece: all from its first `moof` box on.
pub fn content(piece: &[u8]) -> Option<&[u8]> {
    piece.get(index::inside(piece, &[b"moof"])?.start - 8..)
}

/// Correct the time of a piece in place. nginx counts the delay of the first
/// picture twice: in the time at which the piece is decoded, and once more in
/// that picture's own offset. Without this the picture is late, by another
/// time in each quality.
pub fn correct(piece: &mut [u8]) {
    let Some((place, time)) = late(piece) else { return };
    let bytes = place.len();
    piece[place].copy_from_slice(&time.to_be_bytes()[8 - bytes..]);
}

/// Where the decoding time of a piece is written, and what it should be.
fn late(piece: &[u8]) -> Option<(std::ops::Range<usize>, u64)> {
    let number = |place: std::ops::Range<usize>| Some(index::number(piece.get(place)?));
    let index = index::inside(piece, &[b"sidx"])?.start;
    let shown = if number(index..index + 1)? == 0 { number(index + 12..index + 16)? } else { number(index + 12..index + 20)? };
    let decoded = index::inside(piece, &[b"moof", b"traf", b"tfdt"])?.start;
    let decoded = decoded + 4..decoded + if number(decoded..decoded + 1)? == 0 { 8 } else { 12 };
    let samples = index::inside(piece, &[b"moof", b"traf", b"trun"])?.start;
    let flags = number(samples + 1..samples + 4)?;
    let has = |flag: u64| flags & flag != 0;
    // Behind how many samples there are, where their data is and the first
    // one's flags, each sample has a length, a size, flags and its offset.
    let first = samples + 8 + [0x1, 0x4, 0x100, 0x200, 0x400].into_iter().filter(|flag| has(*flag)).count() * 4;
    let offset = number(first..first + 4).filter(|offset| has(0x800) && (1..1 << 31).contains(offset))?;
    let time = number(decoded.clone())?;
    (time == shown).then_some(())?;
    Some((decoded, time.checked_sub(offset)?))
}

#[cfg(test)]
mod tests {
    use super::super::index::tests::atom;
    use super::*;

    fn playlist(pieces: &[(u32, f64)]) -> String {
        let pieces: String = pieces.iter().map(|(number, seconds)| format!("#EXTINF:{seconds:.3},\nabc.mp4/segment-{number}-v1-a1.ts\n")).collect();
        format!("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n{pieces}#EXT-X-ENDLIST\n")
    }

    fn all(files: &[File]) -> Vec<(u32, f64, f64)> {
        files.iter().map(|file| (file.number, file.start, file.end)).collect()
    }

    #[test]
    fn the_picture_has_the_pieces_that_the_playlist_names() {
        let text = playlist(&[(1, 5.0), (3, 6.0), (4, 1.5)]);
        assert_eq!(files(&text, Kind::Video, 12.5).as_deref().map(all), Some(vec![(1, 0.0, 5.0), (3, 5.0, 11.0), (4, 11.0, 12.5)]));
    }

    #[test]
    fn the_sound_has_every_piece_until_its_end() {
        let text = playlist(&[(1, 5.0), (3, 6.0), (4, 1.5)]);
        let expected = vec![(1, 0.0, 2.0), (2, 2.0, 4.0), (3, 4.0, 8.0), (4, 8.0, 12.0), (5, 12.0, 12.5)];
        assert_eq!(files(&text, Kind::Audio, 12.5).as_deref().map(all), Some(expected.clone()));
        // Nothing is asked for that lasts a moment only.
        assert_eq!(files(&text, Kind::Audio, 12.05).as_deref().map(all), Some(expected[..4].to_vec()));
    }

    #[test]
    fn a_playlist_of_another_form_is_refused() {
        let good = playlist(&[(1, 2.0), (2, 2.0), (3, 4.0)]);
        assert!(files(&good, Kind::Audio, 8.0).is_some());
        // Pieces of 6 seconds: the sound of piece 3 is not where the rule says.
        assert_eq!(files(&playlist(&[(1, 6.0), (2, 6.0), (3, 6.0)]), Kind::Audio, 18.0), None);
        for wrong in [good.replace("#EXT-X-ENDLIST", ""), good.replace("#EXT-X-VERSION:3", "#EXT-X-KEY:METHOD=AES-128,URI=\"k\""), good.replace("segment-2", "part-2"), String::new()] {
            assert_eq!(files(&wrong, Kind::Video, 8.0), None, "{wrong}");
        }
    }

    #[test]
    fn a_piece_is_beside_its_playlist() {
        let playlist = "https://river-1.example.com/hls-vod/token/1799190801/2624/abc.mp4.m3u8?i=256x144_138";
        assert_eq!(address(playlist, Kind::Video, Some(7)), "https://river-1.example.com/hls-vod/token/1799190801/2624/abc.mp4/segment-7-v1.m4s");
        assert_eq!(address(playlist, Kind::Audio, None), "https://river-1.example.com/hls-vod/token/1799190801/2624/abc.mp4/init-a1.mp4");
    }

    /// A piece that begins at `shown` of 90000 and is decoded from `decoded` on,
    /// whose first picture is shown `offset` after it is decoded.
    fn piece(shown: u32, decoded: u32, offset: u32) -> Vec<u8> {
        let words = |words: &[u32]| words.iter().flat_map(|word| word.to_be_bytes()).collect::<Vec<_>>();
        let samples = words(&[0x0100_0F01, 2, 120, 3600, 900, 0x0200_0000, offset, 3600, 80, 0x0101_0000, 7200]);
        let traf = [atom(b"tfhd", &words(&[0x0002_0000, 1])), atom(b"tfdt", &words(&[0, decoded])), atom(b"trun", &samples)].concat();
        [
            atom(b"styp", b"iso6"),
            atom(b"sidx", &words(&[0, 1, 90000, shown, 0, 1, 500, 360_000, 0x9000_0000])),
            atom(b"moof", &[atom(b"mfhd", &words(&[0, 1])), atom(b"traf", &traf)].concat()),
            atom(b"mdat", &[7; 40]),
        ].concat()
    }

    #[test]
    fn a_delay_that_was_counted_twice_is_taken_out() {
        let mut late = piece(194_400, 194_400, 14_400);
        assert_eq!(start(&late), Some(2.16));
        correct(&mut late);
        assert_eq!(late, piece(194_400, 180_000, 14_400));
        // One that is right stays as it is.
        for mut right in [piece(194_400, 180_000, 14_400), piece(180_000, 180_000, 0)] {
            let before = right.clone();
            correct(&mut right);
            assert_eq!(right, before);
        }
    }

    #[test]
    fn the_content_of_a_piece_begins_with_its_first_moof() {
        let piece = piece(0, 0, 0);
        let content = content(&piece).unwrap();
        assert_eq!(&content[4..8], b"moof");
        assert!(piece.ends_with(content) && content.ends_with(&[7; 40]));
        assert_eq!(super::content(b"nothing"), None);
        correct(&mut b"nothing".to_vec());
    }
}
