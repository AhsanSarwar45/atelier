//! Source separation. sherpa-onnx's crate links it but does not declare it. The layout is that
//! of `c-api.h` in v2.0.4, so check it when the crate's version changes.
use std::ffi::{c_char, c_void, CString};
use std::ptr;
use std::slice::from_raw_parts;

#[repr(C)]
struct Config {
    vocals: *const c_char,
    accompaniment: *const c_char,
    uvr: *const c_char,
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
}

#[repr(C)]
struct Stem {
    samples: *const *const f32,
    num_channels: i32,
    n: i32,
}

#[repr(C)]
struct Output {
    stems: *const Stem,
    num_stems: i32,
    sample_rate: i32,
}

extern "C" {
    fn SherpaOnnxCreateOfflineSourceSeparation(config: *const Config) -> *const c_void;
    fn SherpaOnnxDestroyOfflineSourceSeparation(separator: *const c_void);
    fn SherpaOnnxOfflineSourceSeparationProcess(
        separator: *const c_void,
        samples: *const *const f32,
        num_channels: i32,
        num_samples: i32,
        sample_rate: i32,
    ) -> *const Output;
    fn SherpaOnnxDestroySourceSeparationOutput(output: *const Output);
}

pub const RATE: u32 = 44_100;
/// The library divides by zero below the length of one of its windows.
const SHORTEST: usize = 4096;

pub type Stereo = [Vec<f32>; 2];

pub struct Separator(*const c_void);

impl Separator {
    pub fn new(vocals: &str, accompaniment: &str, num_threads: i32) -> Option<Self> {
        let [vocals, accompaniment] = [vocals, accompaniment].map(|path| CString::new(path).ok());
        let (vocals, accompaniment) = (vocals?, accompaniment?);
        let config = Config {
            vocals: vocals.as_ptr(),
            accompaniment: accompaniment.as_ptr(),
            uvr: ptr::null(),
            num_threads,
            debug: 0,
            provider: c"cpu".as_ptr(),
        };
        // SAFETY: the strings outlive the call, and the library copies them.
        let separator = unsafe { SherpaOnnxCreateOfflineSourceSeparation(&config) };
        (!separator.is_null()).then_some(Self(separator))
    }

    /// The voice and everything else, both as long as `sound`. The first and last instants are garbled.
    pub fn split(&self, mut sound: Stereo) -> Option<[Stereo; 2]> {
        let length = sound[0].len();
        for channel in &mut sound {
            channel.resize(length.max(SHORTEST), 0.0);
        }
        let channels = sound.each_ref().map(|channel| channel.as_ptr());
        let samples = i32::try_from(sound[0].len()).ok()?;
        // SAFETY: both channels have `samples` values, and the output is read before it is freed.
        unsafe {
            let output = SherpaOnnxOfflineSourceSeparationProcess(self.0, channels.as_ptr(), 2, samples, RATE as i32);
            let stems = output.as_ref().filter(|output| output.num_stems == 2 && output.sample_rate == RATE as i32);
            let parts = stems.map(|output| from_raw_parts(output.stems, 2)).filter(|stems| stems.iter().all(|stem| stem.num_channels == 2));
            let parts = parts.map(|stems| {
                [0, 1].map(|stem| {
                    let stem: &Stem = &stems[stem];
                    [0, 1].map(|channel| {
                        let heard = from_raw_parts(*stem.samples.add(channel), stem.n as usize);
                        let mut part = heard[..heard.len().min(length)].to_vec();
                        part.resize(length, 0.0);
                        part
                    })
                })
            });
            if !output.is_null() {
                SherpaOnnxDestroySourceSeparationOutput(output);
            }
            parts
        }
    }
}

impl Drop for Separator {
    fn drop(&mut self) {
        // SAFETY: the pointer came from the library and is freed once.
        unsafe { SherpaOnnxDestroyOfflineSourceSeparation(self.0) }
    }
}
