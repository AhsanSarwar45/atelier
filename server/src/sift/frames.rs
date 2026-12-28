//! Twelve images of a video for its score: from the site's own preview
//! images, or from its smallest stream.

use futures::stream::{self, StreamExt};

use super::sources::{bilibili, Found, Kind, Sheet, Site};
use super::{ffmpeg, streams, Sift};

const MANY: usize = 12;
const SHEETS: usize = 4;
const WIDTH: usize = 320;
const HEIGHT: usize = 180;
const SIZE: usize = WIDTH * HEIGHT * 3;
/// The brightest value of an image that shows nothing.
const BLACK: u8 = 24;

/// JPEG images evenly spread over the video, none when they cannot be had.
pub async fn of(sift: &Sift, id: &str, found: &Found) -> Vec<Vec<u8>> {
    let sheets = match Site::of(id) {
        Some((Site::Bilibili, own)) if found.sheets.is_empty() => bilibili::sheets(sift, own, found).await,
        _ => found.sheets.clone(),
    };
    let images = from_sheets(sift, found, &sheets).await;
    if !images.is_empty() {
        return images;
    }
    from_stream(sift, found).await
}

async fn from_sheets(sift: &Sift, found: &Found, sheets: &[Sheet]) -> Vec<Vec<u8>> {
    let step = (sheets.len() as f64 / SHEETS as f64).max(1.0);
    let chosen: Vec<&Sheet> = (0..SHEETS).filter_map(|at| sheets.get((at as f64 * step) as usize)).collect();
    let mut tiles: Vec<u8> = Vec::new();
    for sheet in chosen {
        let mut request = sift.web.get(&sheet.url);
        for (name, value) in &found.headers {
            request = request.header(name, value);
        }
        let Ok(answer) = request.send().await.and_then(reqwest::Response::error_for_status) else { continue };
        let Ok(bytes) = answer.bytes().await else { continue };
        match split_sheet(sheet, bytes.to_vec()).await {
            Ok(raw) => tiles.extend(raw.chunks_exact(SIZE).filter(|tile| tile.iter().any(|value| *value > BLACK)).flatten()),
            Err(error) => tracing::info!("Sift: a sheet of images was not read: {error}"),
        }
    }
    let many = tiles.len() / SIZE;
    if many == 0 {
        return Vec::new();
    }
    let chosen: Vec<u8> = (0..MANY.min(many)).flat_map(|at| {
        let from = at * many / MANY.min(many) * SIZE;
        tiles[from..from + SIZE].iter().copied()
    }).collect();
    let size = format!("{WIDTH}x{HEIGHT}");
    let made = ffmpeg::run(&["-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &size, "-i", "pipe:0", "-c:v", "mjpeg", "-q:v", "4", "-f", "image2pipe", "pipe:1"], Some(chosen), 30).await;
    split(&made.unwrap_or_default())
}

/// The images of a sheet one after another, each of `SIZE` bytes.
async fn split_sheet(sheet: &Sheet, bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let (width, height) = (sheet.width * sheet.columns, sheet.height * sheet.rows);
    // The last sheet can have fewer rows than the others. RGB also has odd widths.
    let filter = format!("format=rgb24,crop='min(iw,{width})':'min(ih,{height})':0:0,pad={width}:{height}:0:0,untile={}x{},scale={WIDTH}:{HEIGHT}", sheet.columns, sheet.rows);
    ffmpeg::run(&["-i", "pipe:0", "-vf", &filter, "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"], Some(bytes), 30).await
}

/// The images in a row of JPEG files.
fn split(row: &[u8]) -> Vec<Vec<u8>> {
    let starts: Vec<usize> = row.windows(3).enumerate().filter(|(_, three)| *three == [0xff, 0xd8, 0xff]).map(|(at, _)| at).collect();
    starts.iter().enumerate().map(|(n, at)| row[*at..starts.get(n + 1).copied().unwrap_or(row.len())].to_vec()).collect()
}

async fn from_stream(sift: &Sift, found: &Found) -> Vec<Vec<u8>> {
    let seconds: f64 = found.parts.iter().map(|part| part.seconds).sum();
    let moments: Vec<f64> = (0..MANY).map(|at| (at as f64 + 0.5) / MANY as f64 * seconds).collect();
    let image = |moment: f64| async move {
        let part = found.parts.iter().find(|part| moment < part.start + part.seconds).or(found.parts.last())?;
        let track = part.tracks.iter().filter(|track| track.kind == Kind::Video && track.mime == "video/mp4").min_by_key(|track| (track.height, track.bandwidth))?;
        let local = moment - part.start;
        let place = *streams::place(sift, found, track).await.ok()?;
        let pieces = streams::pieces(sift, found, track).await.ok()??;
        let piece = pieces.iter().find(|piece| local < piece.end).or(pieces.last())?;
        let mut file = streams::bytes(sift, found, track, 0, place.init - 1).await.ok()?.to_vec();
        file.extend_from_slice(&streams::bytes(sift, found, track, piece.first, piece.last).await.ok()?);
        // Decoded up to the moment itself: a short video has fewer pieces than images.
        let skip = format!("select='gte(t-start_t\\,{:.2})',scale={WIDTH}:-2", (local - piece.start).max(0.0));
        let args = |filter| ["-i", "pipe:0", "-vf", filter, "-frames:v", "1", "-c:v", "mjpeg", "-q:v", "4", "-f", "image2pipe", "pipe:1"];
        let made = ffmpeg::run(&args(&skip), Some(file.clone()), 30).await.ok().filter(|image| !image.is_empty());
        match made {
            Some(image) => Some(image),
            None => ffmpeg::run(&args(&format!("scale={WIDTH}:-2")), Some(file), 30).await.ok().filter(|image| !image.is_empty()),
        }
    };
    stream::iter(moments).map(image).buffered(4).boxed().filter_map(|image| async move { image }).collect().await
}

#[cfg(test)]
mod tests {
    use super::{ffmpeg, split_sheet, Sheet, SIZE};

    #[tokio::test]
    async fn a_sheet_of_images_with_an_odd_width_is_split() {
        let sheet = Sheet { url: String::new(), columns: 5, rows: 5, width: 159, height: 90 };
        let whole = ffmpeg::run(&["-f", "lavfi", "-i", "testsrc=s=800x450", "-frames:v", "1", "-pix_fmt", "yuv420p", "-c:v", "mjpeg", "-strict", "unofficial", "-f", "image2pipe", "pipe:1"], None, 30).await.unwrap();
        assert_eq!(split_sheet(&sheet, whole).await.map(|images| images.len() / SIZE), Ok(25));
    }

    #[test]
    fn a_row_of_pictures_is_split() {
        let row = [&[0xff, 0xd8, 0xff, 1, 2][..], &[0xff, 0xd8, 0xff, 3][..]].concat();
        assert_eq!(super::split(&row), [vec![0xff, 0xd8, 0xff, 1, 2], vec![0xff, 0xd8, 0xff, 3]]);
        assert!(super::split(&[]).is_empty());
    }
}
