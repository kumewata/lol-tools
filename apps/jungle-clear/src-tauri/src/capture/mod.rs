//! Records the game window to `<Videos>/Jungle Lap/<id>/` while the Live
//! Client Data API answers, and writes the files `recording.rs` reads back:
//! `video.mp4` (fragmented, so a crash leaves it playable), `recording.json`
//! and `timeline.json`.
//!
//! Every time here is in 100 ns ticks of the Windows performance counter
//! (QPC), the clock the captured frames are stamped with. A poll notes the
//! tick midway through its request next to the `gameTime` it read, so a game
//! time maps to a video position without guessing.
//!
//! Only the capture itself is Windows-only (`win.rs`); everything else is
//! plain Rust and tested on any OS.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

#[cfg(windows)]
mod win;
#[cfg(windows)]
use win as platform;

#[cfg(not(windows))]
mod unsupported;
#[cfg(not(windows))]
use unsupported as platform;

pub use platform::ticks_now;

/// Ticks per second (100 ns ticks).
pub const TICKS_PER_SEC: i64 = 10_000_000;
/// How often the game window is looked for while connected but not recording.
const SEARCH_EVERY: i64 = 2 * TICKS_PER_SEC;
/// How often `timeline.json` is rewritten while recording.
const FLUSH_EVERY: i64 = 2 * TICKS_PER_SEC;
/// Free space a recording needs to start.
const MIN_FREE_BYTES: u64 = 1 << 30;
/// Marks a `recording.json` as written by this app, so only those are deleted.
/// Kept from the name Jungle Clear so recordings made before the rename count.
const SOURCE: &str = "jungle-clear";

/// How the game is recorded. Kept in the data file's `settings.recording`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordSettings {
    /// Record while the game runs.
    pub enabled: bool,
    /// Video height in pixels; the width keeps the window's aspect ratio.
    pub height: u32,
    pub fps: u32,
    /// Bits per second (constant bit rate).
    pub bitrate: u32,
    /// Oldest recordings made by this app are deleted beyond this many GB in total.
    pub max_total_gb: f64,
}

impl Default for RecordSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            height: 1080,
            fps: 30,
            bitrate: 8_000_000,
            max_total_gb: 20.0,
        }
    }
}

/// What the encoder is given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EncodeConfig {
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
}

// `output_size`, `fit` and `Pacer` are used by `win.rs` only; they live here
// to be tested on any OS.

/// Video size for a `width`×`height` window: at most `max_height` tall (never
/// scaled up), the window's aspect ratio, both sides even for NV12.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn output_size(width: u32, height: u32, max_height: u32) -> (u32, u32) {
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    let h = height.min(max_height).max(2);
    let w = f64::from(width.max(1)) * f64::from(h) / f64::from(height.max(1));
    (even(w), even(f64::from(h)))
}

/// Where a `width`×`height` image goes in a `out_w`×`out_h` frame: as large
/// as fits with its aspect ratio kept, centered. `(left, top, right, bottom)`.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn fit(width: u32, height: u32, out_w: u32, out_h: u32) -> (i32, i32, i32, i32) {
    let scale = f64::min(
        f64::from(out_w) / f64::from(width.max(1)),
        f64::from(out_h) / f64::from(height.max(1)),
    );
    let (w, h) = (
        (f64::from(width) * scale).round() as i32,
        (f64::from(height) * scale).round() as i32,
    );
    let (x, y) = ((out_w as i32 - w) / 2, (out_h as i32 - h) / 2);
    (x, y, x + w, y + h)
}

/// Picks which captured frames to encode so the video stays near `fps`.
/// The game window delivers frames at its own rate (and none while nothing
/// changes); a frame is kept once its time reaches the next slot.
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Pacer {
    interval: i64,
    next: i64,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Pacer {
    pub fn new(fps: u32) -> Self {
        Self {
            interval: TICKS_PER_SEC / i64::from(fps.max(1)),
            next: i64::MIN,
        }
    }

    /// Ticks one frame lasts.
    pub fn interval(&self) -> i64 {
        self.interval
    }

    /// Whether to keep a frame captured at tick `t`.
    pub fn keep(&mut self, t: i64) -> bool {
        if t < self.next {
            return false;
        }
        // After a pause (nothing on screen changed) count from this frame
        // instead of catching up with a burst.
        self.next = if self.next == i64::MIN {
            t + self.interval
        } else {
            (self.next + self.interval).max(t + self.interval / 2)
        };
        true
    }
}

/// What the window shows about recording.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RecordStatus {
    pub enabled: bool,
    /// This OS can record (Windows only).
    pub supported: bool,
    /// Id of the recording being made.
    pub recording: Option<String>,
    /// Why the last recording failed or did not start.
    pub error: Option<String>,
}

/// One poll: the tick it was read at and what it read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimelineSample {
    pub tick: i64,
    pub game_time: f64,
    pub gold: f64,
    pub level: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TimelinePoint {
    video_ms: f64,
    game_time: f64,
    gold: f64,
    level: u32,
}

/// `timeline.json` for `samples` given the tick of the video's first frame:
/// each sample's video position is its tick minus that one.
pub fn timeline_json(samples: &[TimelineSample], first_frame: i64) -> String {
    let points: Vec<TimelinePoint> = samples
        .iter()
        .map(|s| TimelinePoint {
            video_ms: ticks_to_ms(s.tick - first_frame),
            game_time: s.game_time,
            gold: s.gold,
            level: s.level,
        })
        .collect();
    serde_json::to_string(&points).expect("timeline serializes")
}

fn ticks_to_ms(ticks: i64) -> f64 {
    ticks as f64 / (TICKS_PER_SEC / 1000) as f64
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecordingMeta {
    id: String,
    started_at: String,
    /// `"recording"` while being made (and after a crash), then `"ready"`.
    status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    duration_ms: Option<u64>,
    #[serde(default)]
    source: String,
}

/// Formats milliseconds since the Unix epoch as `2026-11-29T04:30:09.080Z`.
pub fn format_utc_ms(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60,
        ms % 1000
    )
}

/// Folder name of a recording started at `ms`: `20261129-043009-080` (UTC),
/// which sorts by time.
pub fn recording_id(ms: u64) -> String {
    let t = format_utc_ms(ms);
    // "2026-11-29T04:30:09.080Z"
    format!(
        "{}{}{}-{}{}{}-{}",
        &t[0..4],
        &t[5..7],
        &t[8..10],
        &t[11..13],
        &t[14..16],
        &t[17..19],
        &t[20..23]
    )
}

/// A recording this app made, as found on disk.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnRecording {
    pub id: String,
    pub dir: PathBuf,
    pub bytes: u64,
}

/// Which of `recordings` (oldest first) to delete so the total stays within
/// `limit` bytes. `keep` is never deleted (the one being made).
pub fn over_limit<'a>(
    recordings: &'a [OwnRecording],
    limit: u64,
    keep: &str,
) -> Vec<&'a OwnRecording> {
    let mut total: u64 = recordings.iter().map(|r| r.bytes).sum();
    let mut doomed = Vec::new();
    for r in recordings {
        if total <= limit {
            break;
        }
        if r.id != keep {
            total -= r.bytes;
            doomed.push(r);
        }
    }
    doomed
}

/// The recordings under `root` this app made (their `recording.json` says
/// so), oldest first. Anything else in the folder is left alone.
pub fn own_recordings(root: &Path) -> Vec<OwnRecording> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found: Vec<OwnRecording> = entries
        .flatten()
        .filter_map(|e| {
            let dir = e.path();
            let meta: RecordingMeta =
                serde_json::from_str(&fs::read_to_string(dir.join("recording.json")).ok()?).ok()?;
            (meta.source == SOURCE && dir.file_name()?.to_str()? == meta.id).then(|| {
                let bytes = fs::read_dir(&dir)
                    .map(|files| {
                        files
                            .flatten()
                            .filter_map(|f| f.metadata().ok())
                            .filter(|m| m.is_file())
                            .map(|m| m.len())
                            .sum()
                    })
                    .unwrap_or(0);
                OwnRecording {
                    id: meta.id,
                    dir,
                    bytes,
                }
            })
        })
        .collect();
    // Ids are UTC times, so they sort by age.
    found.sort_by(|a, b| a.id.cmp(&b.id));
    found
}

/// Deletes this app's oldest recordings under `root` beyond `max_total_gb`.
fn clean_up(root: &Path, max_total_gb: f64, keep: &str) {
    let limit = (max_total_gb.max(0.0) * 1e9) as u64;
    for r in over_limit(&own_recordings(root), limit, keep) {
        if let Err(err) = fs::remove_dir_all(&r.dir) {
            eprintln!("failed to delete recording {}: {err}", r.dir.display());
        }
    }
}

/// Writes `text` to `path` through a temporary file, so a crash never leaves
/// half a file.
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

/// The recording being made.
struct Active {
    id: String,
    dir: PathBuf,
    started_ms: u64,
    samples: Vec<TimelineSample>,
    last_flush: i64,
    capture: platform::Capture,
}

impl Active {
    fn write_meta(&self, status: &str, duration_ms: Option<u64>) -> std::io::Result<()> {
        let meta = RecordingMeta {
            id: self.id.clone(),
            started_at: format_utc_ms(self.started_ms),
            status: status.into(),
            duration_ms,
            source: SOURCE.into(),
        };
        write_atomic(
            &self.dir.join("recording.json"),
            &serde_json::to_string(&meta).expect("meta serializes"),
        )
    }

    /// Rewrites `timeline.json` once the first frame's time is known.
    fn flush(&mut self, at: i64) {
        self.last_flush = at;
        let Some(first) = self.capture.first_frame() else {
            return;
        };
        if let Err(err) = write_atomic(
            &self.dir.join("timeline.json"),
            &timeline_json(&self.samples, first),
        ) {
            eprintln!("failed to write the timeline of {}: {err}", self.id);
        }
    }

    /// Finishes the video and the files next to it.
    fn finish(mut self) -> Result<(), String> {
        let first = self.capture.first_frame();
        let last = self.capture.stop();
        self.flush(ticks_now());
        let duration_ms = first
            .zip(last.as_ref().ok().copied().flatten())
            .map(|(a, b)| ticks_to_ms(b - a).max(0.0) as u64);
        if let Err(err) = self.write_meta("ready", duration_ms) {
            eprintln!("failed to finish {}: {err}", self.id);
        }
        last.map(|_| ())
    }
}

/// Starts and stops recordings as the game comes and goes.
pub struct Recorder {
    /// `<Videos>/Jungle Lap`, `None` when there is no video folder.
    root: Option<PathBuf>,
    active: Option<Active>,
    /// When to look for the game window next.
    next_search: i64,
    error: Option<String>,
    /// `RecordSettings::max_total_gb` as last given, for cleaning up on stop.
    max_total_gb: f64,
    /// Moves on whenever a recording starts or finishes (or old ones are
    /// deleted), so whoever keeps a list of recordings reads it again.
    changes: Arc<AtomicU64>,
}

impl Recorder {
    pub fn new(root: Option<PathBuf>) -> Self {
        Self {
            root,
            active: None,
            next_search: i64::MIN,
            error: None,
            max_total_gb: RecordSettings::default().max_total_gb,
            changes: Arc::default(),
        }
    }

    /// See `changes`: shared with the review, which reads it before using
    /// its list of recordings.
    pub fn changes(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.changes)
    }

    fn changed(&self) {
        self.changes.fetch_add(1, Ordering::AcqRel);
    }

    pub fn status(&self, settings: &RecordSettings) -> RecordStatus {
        RecordStatus {
            enabled: settings.enabled,
            supported: platform::SUPPORTED,
            recording: self.active.as_ref().map(|a| a.id.clone()),
            error: self.error.clone(),
        }
    }

    /// A poll read the game at tick `sample.tick` (`now_ms` on the wall
    /// clock). Starts recording if it should and can, and notes the sample.
    /// Returns the id of the recording being made.
    pub fn sample(
        &mut self,
        settings: &RecordSettings,
        sample: TimelineSample,
        now_ms: u64,
    ) -> Option<String> {
        self.max_total_gb = settings.max_total_gb;
        if !settings.enabled || !platform::SUPPORTED {
            self.stop();
            return None;
        }
        if let Some(err) = self.active.as_ref().and_then(|a| a.capture.failure()) {
            self.error = Some(err);
            self.stop();
            // Try again after a pause, as if the window had not been found.
            self.next_search = sample.tick + SEARCH_EVERY;
        }
        if self.active.is_none() && sample.tick >= self.next_search {
            self.next_search = sample.tick + SEARCH_EVERY;
            self.try_start(settings, now_ms);
        }
        let active = self.active.as_mut()?;
        active.samples.push(sample);
        if sample.tick - active.last_flush >= FLUSH_EVERY {
            active.flush(sample.tick);
        }
        Some(active.id.clone())
    }

    fn try_start(&mut self, settings: &RecordSettings, now_ms: u64) {
        let Some(root) = self.root.clone() else {
            self.error = Some("ビデオフォルダが分からないので録画できません".into());
            return;
        };
        // Not found yet (loading screen, minimized): look again later.
        let Some(window) = platform::find_game_window() else {
            return;
        };
        if let Err(err) = fs::create_dir_all(&root) {
            self.error = Some(format!("{} を作れません: {err}", root.display()));
            return;
        }
        if platform::free_bytes(&root).is_some_and(|b| b < MIN_FREE_BYTES) {
            self.error = Some("空き容量が 1GB 未満なので録画しません".into());
            return;
        }
        let id = recording_id(now_ms);
        clean_up(&root, settings.max_total_gb, &id);
        let dir = root.join(&id);
        let started = fs::create_dir_all(&dir)
            .map_err(|e| e.to_string())
            .and_then(|()| {
                platform::Capture::start(
                    window,
                    &dir.join("video.mp4"),
                    EncodeConfig {
                        height: settings.height,
                        fps: settings.fps,
                        bitrate: settings.bitrate,
                    },
                )
            });
        match started {
            Ok(capture) => {
                let active = Active {
                    id,
                    dir,
                    started_ms: now_ms,
                    samples: Vec::new(),
                    last_flush: i64::MIN,
                    capture,
                };
                if let Err(err) = active.write_meta("recording", None) {
                    eprintln!("failed to write recording.json of {}: {err}", active.id);
                }
                self.error = None;
                self.active = Some(active);
                self.changed();
            }
            Err(err) => {
                // Only the empty folder just made for it is removed.
                let _ = fs::remove_dir_all(&dir);
                self.error = Some(format!("録画を始められません: {err}"));
            }
        }
    }

    /// The game went away, the app is closing, or recording was turned off.
    pub fn stop(&mut self) {
        let Some(active) = self.active.take() else {
            return;
        };
        if let Err(err) = active.finish() {
            self.error = Some(format!("録画の終わりでエラーが起きました: {err}"));
        }
        self.next_search = i64::MIN;
        if let Some(root) = &self.root {
            // Nothing is being made now, so every own recording may go.
            clean_up(root, self.max_total_gb, "");
        }
        self.changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "jungle-clear-capture-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn formats_utc_times_and_ids() {
        assert_eq!(format_utc_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(format_utc_ms(1_795_926_609_080), "2026-11-29T04:30:09.080Z");
        assert_eq!(format_utc_ms(1_709_164_801_500), "2024-02-29T00:00:01.500Z");
        assert_eq!(recording_id(1_795_926_609_080), "20261129-043009-080");
    }

    #[test]
    fn video_is_at_most_the_height_asked_with_the_window_aspect() {
        // The owner's 1440p borderless window becomes 1080p.
        assert_eq!(output_size(2560, 1440, 1080), (1920, 1080));
        assert_eq!(output_size(1920, 1080, 1080), (1920, 1080));
        // Never scaled up; odd sides become even.
        assert_eq!(output_size(1280, 720, 1080), (1280, 720));
        assert_eq!(output_size(1025, 769, 1080), (1026, 770));
        assert_eq!(output_size(1920, 1200, 1080), (1728, 1080));
    }

    #[test]
    fn a_resized_window_is_letterboxed_into_the_video() {
        assert_eq!(fit(2560, 1440, 1920, 1080), (0, 0, 1920, 1080));
        // Narrower than the video: bars left and right.
        assert_eq!(fit(1440, 1080, 1920, 1080), (240, 0, 1680, 1080));
        // Wider: bars above and below.
        assert_eq!(fit(3840, 1080, 1920, 1080), (0, 270, 1920, 810));
    }

    #[test]
    fn pacer_keeps_about_fps_frames_a_second() {
        let ms = TICKS_PER_SEC / 1000;
        // A 144 Hz game for one second at 30 fps.
        let mut p = Pacer::new(30);
        let kept = (0..144).filter(|i| p.keep(i * TICKS_PER_SEC / 144)).count();
        assert!((29..=31).contains(&kept), "{kept}");
        // After two seconds with no frames, no burst: one frame, then slots
        // again from it (at least half a frame later).
        let mut p = Pacer::new(30);
        assert!(p.keep(0));
        assert!(p.keep(2000 * ms));
        assert!(!p.keep(2010 * ms));
        assert!(p.keep(2034 * ms));
        assert_eq!(p.interval(), 333_333);
    }

    #[test]
    fn timeline_maps_poll_ticks_to_video_positions() {
        let first = 50 * TICKS_PER_SEC;
        let s = |tick, game_time| TimelineSample {
            tick,
            game_time,
            gold: 500.0,
            level: 1,
        };
        // A poll before the first frame lands before the video's start.
        let samples = [
            s(first - TICKS_PER_SEC / 4, 10.0),
            s(first + 2 * TICKS_PER_SEC + 5_000, 12.25),
        ];
        let json: serde_json::Value =
            serde_json::from_str(&timeline_json(&samples, first)).unwrap();
        assert_eq!(json[0]["videoMs"], -250.0);
        assert_eq!(json[1]["videoMs"], 2000.5);
        assert_eq!(json[1]["gameTime"], 12.25);
        assert_eq!(json[1]["gold"], 500.0);
        assert_eq!(json[1]["level"], 1);
    }

    #[test]
    fn own_files_read_back_as_a_recording() {
        let root = temp_dir("roundtrip");
        let dir = root.join("20261129-043009-080");
        fs::create_dir_all(&dir).unwrap();
        let meta = RecordingMeta {
            id: "20261129-043009-080".into(),
            started_at: format_utc_ms(1_795_926_609_080),
            status: "recording".into(),
            duration_ms: None,
            source: SOURCE.into(),
        };
        write_atomic(
            &dir.join("recording.json"),
            &serde_json::to_string(&meta).unwrap(),
        )
        .unwrap();
        let first = 7 * TICKS_PER_SEC;
        let samples: Vec<TimelineSample> = (0..10)
            .map(|i| TimelineSample {
                tick: first + i * TICKS_PER_SEC / 4,
                game_time: 100.0 + i as f64 * 0.25,
                gold: 500.0,
                level: 1,
            })
            .collect();
        write_atomic(&dir.join("timeline.json"), &timeline_json(&samples, first)).unwrap();
        fs::write(dir.join("video.mp4"), b"").unwrap();
        // Readable while still being made (or after a crash).
        let rec = crate::recording::load(&dir).unwrap();
        assert_eq!(rec.started_at_ms, 1_795_926_609_080);
        assert!((rec.video_at(101.0).unwrap() - 1.0).abs() < 1e-9);
        assert!((rec.game_time_at(0.5).unwrap() - 100.5).abs() < 1e-9);
        assert!(!dir.join("recording.json.tmp").exists());
        fs::remove_dir_all(root).unwrap();
    }

    fn own(id: &str, bytes: u64) -> OwnRecording {
        OwnRecording {
            id: id.into(),
            dir: PathBuf::from(id),
            bytes,
        }
    }

    #[test]
    fn deletes_the_oldest_beyond_the_limit_but_never_the_kept_one() {
        let recs = [own("a", 5), own("b", 4), own("c", 3), own("d", 2)];
        let ids = |v: Vec<&OwnRecording>| v.into_iter().map(|r| r.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(over_limit(&recs, 14, "")), Vec::<String>::new());
        assert_eq!(ids(over_limit(&recs, 13, "")), ["a"]);
        assert_eq!(ids(over_limit(&recs, 5, "")), ["a", "b"]);
        // The oldest is being made: the next ones go instead.
        assert_eq!(ids(over_limit(&recs, 8, "a")), ["b", "c"]);
        assert_eq!(ids(over_limit(&recs, 0, "d")), ["a", "b", "c"]);
    }

    #[test]
    fn only_own_recordings_are_counted_and_deleted() {
        let root = temp_dir("cleanup");
        let make = |id: &str, source: &str, bytes: usize| {
            let dir = root.join(id);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("recording.json"),
                format!(r#"{{"id":"{id}","startedAt":"x","status":"ready","source":"{source}"}}"#),
            )
            .unwrap();
            fs::write(dir.join("video.mp4"), vec![0u8; bytes]).unwrap();
        };
        make("20261101-000000-000", SOURCE, 3000);
        make("20261102-000000-000", "someone-else", 9000);
        make("20261103-000000-000", SOURCE, 3000);
        fs::create_dir_all(root.join("notes")).unwrap();
        let found = own_recordings(&root);
        assert_eq!(
            found.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["20261101-000000-000", "20261103-000000-000"]
        );
        assert!(found.iter().all(|r| r.bytes > 3000));
        // 6 KB of own recordings against a 5 KB limit: the older one goes.
        clean_up(&root, 5e-6, "");
        assert!(!root.join("20261101-000000-000").exists());
        assert!(root.join("20261102-000000-000").exists());
        assert!(root.join("20261103-000000-000").exists());
        assert!(root.join("notes").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn disabled_or_unsupported_never_records() {
        let root = temp_dir("disabled");
        let mut r = Recorder::new(Some(root.clone()));
        let off = RecordSettings {
            enabled: false,
            ..RecordSettings::default()
        };
        let sample = TimelineSample {
            tick: 0,
            game_time: 1.0,
            gold: 500.0,
            level: 1,
        };
        assert_eq!(r.sample(&off, sample, 0), None);
        assert_eq!(r.status(&off).recording, None);
        if !platform::SUPPORTED {
            assert_eq!(r.sample(&RecordSettings::default(), sample, 0), None);
            assert!(fs::read_dir(&root).unwrap().next().is_none());
        }
        fs::remove_dir_all(root).unwrap();
    }
}
