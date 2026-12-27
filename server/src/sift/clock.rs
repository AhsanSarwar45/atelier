//! Sift's time. A test runs it faster and moves it forward, so what takes
//! hours is over in seconds.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How often a wait looks at a test's clock again.
const TEST_STEP: Duration = Duration::from_millis(40);
/// How often a wait looks at the computer's clock again: it goes on while
/// the computer sleeps, and a wait of the program's own does not.
const STEP: f64 = 30.0;

#[derive(Clone, Debug)]
pub struct Clock {
    test: Option<PathBuf>,
}

impl Clock {
    /// The computer's clock, or the one in the file `ATELIER_SIFT_CLOCK` names.
    pub fn new() -> Self {
        Self { test: std::env::var_os("ATELIER_SIFT_CLOCK").map(PathBuf::from) }
    }

    /// Seconds since 1970.
    pub fn now(&self) -> f64 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64();
        self.test.as_deref().and_then(|file| moved(file, now)).unwrap_or(now)
    }

    /// The day `days` ago, as `2026-12-27`.
    pub fn day(&self, days: i64) -> String {
        date(self.now() - days as f64 * 86_400.0)
    }

    pub async fn sleep(&self, seconds: f64) {
        self.until(self.now() + seconds).await;
    }

    pub async fn until(&self, moment: f64) {
        loop {
            let left = moment - self.now();
            if left <= 0.0 {
                return;
            }
            let step = if self.test.is_some() { TEST_STEP } else { Duration::from_secs_f64(left.min(STEP)) };
            tokio::time::sleep(step).await;
        }
    }
}

/// What a test's file makes of `now`: `OFFSET RATE SINCE`.
fn moved(file: &Path, now: f64) -> Option<f64> {
    let text = std::fs::read_to_string(file).ok()?;
    let mut parts = text.split_whitespace().map(|part| part.parse::<f64>().ok());
    let (offset, rate, since) = (parts.next()??, parts.next()??, parts.next()??);
    Some(since + (now - since) * rate + offset)
}

/// The day of `moment`, as `2026-12-27`.
pub fn date(moment: f64) -> String {
    chrono::DateTime::from_timestamp(moment as i64, 0).unwrap_or_default().format("%Y-%m-%d").to_string()
}

/// `moment` as the pages read it.
pub fn stamp(moment: f64) -> String {
    chrono::DateTime::from_timestamp(moment as i64, 0).unwrap_or_default().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// `seconds` into a video as a person writes it: `0:07`, `1:02:03`.
pub fn position(seconds: f64) -> String {
    let whole = seconds.max(0.0) as u64;
    match whole / 3600 {
        0 => format!("{}:{:02}", whole / 60, whole % 60),
        hours => format!("{hours}:{:02}:{:02}", whole / 60 % 60, whole % 60),
    }
}

/// How many days lie between the date `published` and `now`; `None` when it
/// is not a date.
pub fn days_since(published: &str, now: f64) -> Option<f64> {
    let day = chrono::NaiveDate::parse_from_str(published.get(..10)?, "%Y-%m-%d").ok()?;
    Some((now - day.and_hms_opt(0, 0, 0)?.and_utc().timestamp() as f64) / 86_400.0)
}
