//! Where the index of a media file is, and what it says. A player needs both
//! before it can ask for any moment of the file.

use std::ops::Range;

/// How much of the start of a file holds its index, or says where it is.
pub const HEAD: usize = 4096;

/// The first `init` bytes start a decoder; the index is `first` to `last`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub init: u64,
    pub first: u64,
    pub last: u64,
}

/// A piece of a file that can be decoded by itself, with what starts the decoder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub first: u64,
    pub last: u64,
    pub start: f64,
    pub end: f64,
}

/// The place of the index in the file that begins with `head`.
pub fn place(head: &[u8]) -> Option<Place> {
    let (first, bytes) = if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) { cues(head)? } else { sidx(head)? };
    Some(Place { init: first, first, last: first.checked_add(bytes)?.checked_sub(1)? })
}

pub fn number(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |sum, byte| sum << 8 | u64::from(*byte))
}

/// Where the content of an MP4 box is, by the names of the boxes around it and
/// its own: the first of each name.
pub fn inside(file: &[u8], names: &[&[u8; 4]]) -> Option<Range<usize>> {
    let mut place = 0..file.len();
    for name in names {
        loop {
            let size = usize::try_from(number(file.get(place.start..place.start + 4)?)).ok().filter(|size| *size >= 8)?;
            let end = place.start.checked_add(size).filter(|end| *end <= place.end)?;
            if file.get(place.start + 4..place.start + 8)? == *name {
                place = place.start + 8..end;
                break;
            }
            place.start = end;
        }
    }
    Some(place)
}

/// The `sidx` box of an MP4 file: where it begins and how long it is.
fn sidx(head: &[u8]) -> Option<(u64, u64)> {
    let mut at = 0_usize;
    loop {
        let size = number(head.get(at..at + 4)?);
        let name = head.get(at + 4..at + 8)?;
        let size = if size == 1 { number(head.get(at + 8..at + 16)?) } else { size };
        if name == b"sidx" {
            return Some((at as u64, size)).filter(|_| size >= 8);
        }
        at = at.checked_add(usize::try_from(size).ok().filter(|size| *size >= 8)?)?;
    }
}

/// An element of a WebM file at `at`: its ID, and where its content begins
/// and how long that is.
fn element(head: &[u8], at: usize) -> Option<(u64, usize, u64)> {
    let long = |at: usize| head.get(at).map(|byte| byte.leading_zeros() as usize + 1).filter(|length| *length <= 8);
    let name = long(at)?;
    let id = number(head.get(at..at + name)?);
    let size = long(at + name)?;
    let bytes = number(head.get(at + name..at + name + size)?) & ((1 << (7 * size)) - 1);
    Some((id, at + name + size, bytes))
}

/// The `Cues` element of a WebM file.
fn cues(head: &[u8]) -> Option<(u64, u64)> {
    const SEGMENT: u64 = 0x1853_8067;
    const CUES: u64 = 0x1C53_BB6B;
    let mut at = 0_usize;
    loop {
        let (id, content, bytes) = element(head, at)?;
        at = match id {
            CUES => return Some((at as u64, (content - at) as u64 + bytes)),
            SEGMENT => content,
            _ => content.checked_add(usize::try_from(bytes).ok()?)?,
        };
    }
}

/// The pieces that a `sidx` box lists. `after` is the first byte after it.
pub fn pieces(index: &[u8], after: u64) -> Option<Vec<Piece>> {
    let mut rest = index.get(8..)?;
    let mut take = |bytes: usize| -> Option<u64> {
        let (taken, left) = rest.split_at_checked(bytes)?;
        rest = left;
        Some(number(taken))
    };
    let wide = if take(1)? == 0 { 4 } else { 8 };
    take(3 + 4)?;
    let scale = take(4).filter(|scale| *scale > 0)? as f64;
    let (mut time, offset) = (take(wide)?, take(wide)?);
    take(2)?;
    let mut first = after.checked_add(offset)?;
    (0..take(2)?).map(|_| {
        let (bytes, length) = (take(4)? & 0x7FFF_FFFF, take(4)?);
        take(4)?;
        let piece = Piece { first, last: (first + bytes).checked_sub(1)?, start: time as f64 / scale, end: (time + length) as f64 / scale };
        (first, time) = (first + bytes, time + length);
        Some(piece)
    }).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn atom(name: &[u8; 4], content: &[u8]) -> Vec<u8> {
        [&(content.len() as u32 + 8).to_be_bytes()[..], name, content].concat()
    }

    #[test]
    fn the_index_of_an_mp4_file_is_found_and_read() {
        let words = |words: &[u32]| words.iter().flat_map(|word| word.to_be_bytes()).collect::<Vec<_>>();
        // Version 0, a scale of 1000, from second 2, two pieces of 500 and 300 bytes.
        let index = atom(b"sidx", &words(&[0, 1, 1000, 2000, 10, 2, 500, 5000, 0x9000_0000, 300, 1500, 0x9000_0000]));
        let start = [atom(b"ftyp", b"dash"), atom(b"moov", &[0; 700])].concat();
        let file = [start.clone(), index.clone(), atom(b"moof", &[0; 16])].concat();
        let found = place(&file).expect("the index is found");
        assert_eq!((found.init, found.first, found.last), (720, 720, 720 + index.len() as u64 - 1));
        let read = pieces(&index, found.last + 1).expect("the index is read");
        let from = found.last + 11;
        assert_eq!(read, [Piece { first: from, last: from + 499, start: 2.0, end: 7.0 }, Piece { first: from + 500, last: from + 799, start: 7.0, end: 8.5 }]);
    }

    #[test]
    fn the_index_of_a_webm_file_is_found() {
        let file = [
            &[0x1A, 0x45, 0xDF, 0xA3, 0x82, 0, 0][..],
            // The segment has a length of eight bytes.
            &[0x18, 0x53, 0x80, 0x67, 0x01, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF],
            // Something of three bytes comes first.
            &[0x15, 0x49, 0xA9, 0x66, 0x83, 1, 2, 3],
            &[0x1C, 0x53, 0xBB, 0x6B, 0x40, 200],
        ].concat();
        assert_eq!(place(&file), Some(Place { init: 27, first: 27, last: 27 + 6 + 200 - 1 }));
    }

    #[test]
    fn a_box_inside_others_is_found() {
        let file = [atom(b"styp", b"dash"), atom(b"moof", &[atom(b"mfhd", &[0; 8]), atom(b"traf", &atom(b"tfdt", b"time"))].concat())].concat();
        assert_eq!(inside(&file, &[b"moof", b"traf", b"tfdt"]).map(|place| &file[place]), Some(&b"time"[..]));
        assert_eq!(inside(&file, &[b"moof", b"tfdt"]), None);
        assert_eq!(inside(&file[..file.len() - 1], &[b"moof"]), None);
        assert_eq!(inside(&[0; 16], &[b"moof"]), None);
    }

    #[test]
    fn a_file_without_an_index_has_none() {
        assert_eq!(place(&atom(b"moov", &[0; 40])), None);
        assert_eq!(place(&[0; 64]), None);
        assert_eq!(pieces(b"short", 0), None);
    }
}
