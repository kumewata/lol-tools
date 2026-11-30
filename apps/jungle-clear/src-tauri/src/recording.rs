//! Reads the recordings this app saves under `<Videos>/Jungle Clear/<id>/`
//! (written by `capture`). Anything unreadable is skipped: a trial without a
//! readable recording simply has no recording.
//!
//! - `recording.json`: `id`, `startedAt` (UTC, RFC 3339 with `Z`), `status`
//!   (`"recording"` while being made and after a crash, then `"ready"`) and,
//!   once finished, `durationMs`.
//! - `timeline.json`: one entry per poll (every 0.25 s) with `videoMs`
//!   (milliseconds into `video.mp4`), `gameTime` (seconds, the raw clock of
//!   the Live Client Data API, so practice-tool resets do not rewind it),
//!   `gold` (current gold) and `level`.
//! - `video.mp4` next to them (fragmented, so readable while unfinished).
//!
//! A trial is linked to its recording by id when it starts
//! (`Trial::recording`); nothing is matched after the fact.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Folder name under the user's video directory.
pub const ROOT_DIR_NAME: &str = "Jungle Clear";

/// How far (game seconds) outside the synced range a time may be extrapolated.
const EXTRAPOLATE: f64 = 5.0;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecordingFile {
    id: String,
    started_at: String,
    #[serde(default)]
    duration_ms: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncFile {
    game_time: f64,
    video_ms: f64,
    #[serde(default)]
    gold: Option<f64>,
    #[serde(default)]
    level: Option<f64>,
}

/// One `gameTime` ↔ video position pair.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SyncPoint {
    pub game_time: f64,
    pub video_s: f64,
    pub gold: Option<f64>,
    pub level: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub id: String,
    pub video: PathBuf,
    /// Wall-clock start, milliseconds since the Unix epoch.
    pub started_at_ms: u64,
    pub duration_ms: u64,
    /// Sorted by `game_time`.
    pub sync: Vec<SyncPoint>,
}

/// Reads every recording under `root`. Unreadable ones are skipped.
pub fn scan(root: &Path) -> Vec<Recording> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut recordings: Vec<Recording> =
        entries.flatten().filter_map(|e| load(&e.path())).collect();
    recordings.sort_by_key(|r| r.started_at_ms);
    recordings
}

/// Reads one recording folder, or `None` if it is not a usable recording.
/// One still being made (or cut off by a crash) is read as far as it goes.
pub fn load(dir: &Path) -> Option<Recording> {
    let meta: RecordingFile =
        serde_json::from_str(&fs::read_to_string(dir.join("recording.json")).ok()?).ok()?;
    let video = dir.join("video.mp4");
    if !video.is_file() {
        return None;
    }
    let points: Vec<SyncFile> =
        serde_json::from_str(&fs::read_to_string(dir.join("timeline.json")).ok()?).ok()?;
    let mut sync: Vec<SyncPoint> = points
        .into_iter()
        .filter(|p| p.game_time.is_finite() && p.video_ms.is_finite())
        .map(|p| SyncPoint {
            game_time: p.game_time,
            video_s: p.video_ms / 1000.0,
            gold: p.gold,
            level: p.level,
        })
        .collect();
    sync.sort_by(|a, b| a.game_time.total_cmp(&b.game_time));
    if sync.len() < 2 {
        return None;
    }
    let started_at_ms = parse_utc_ms(&meta.started_at)?;
    let duration_ms = meta
        .duration_ms
        .filter(|d| d.is_finite() && *d >= 0.0)
        .map_or_else(
            || (sync[sync.len() - 1].video_s * 1000.0) as u64,
            |d| d as u64,
        );
    Some(Recording {
        id: meta.id,
        video,
        started_at_ms,
        duration_ms,
        sync,
    })
}

/// Parses `2026-11-29T04:30:09.080Z` into milliseconds since the Unix epoch.
fn parse_utc_ms(text: &str) -> Option<u64> {
    let text = text.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, mo, day) = (d.next()??, d.next()??, d.next()??);
    let (hms, frac) = time.split_once('.').unwrap_or((time, "0"));
    let mut t = hms.split(':').map(|p| p.parse::<i64>().ok());
    let (h, mi, s) = (t.next()??, t.next()??, t.next()??);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&day) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    let ms: i64 = format!("{frac:0<3}").get(..3)?.parse().ok()?;
    // Days from 1970-01-01 (Howard Hinnant's days_from_civil).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((mo + 9) % 12) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(((days * 24 + h) * 60 + mi) * 60 * 1000 + s * 1000 + ms).ok()
}

fn lerp(x: f64, x0: f64, x1: f64, y0: f64, y1: f64) -> f64 {
    if x1 > x0 {
        y0 + (y1 - y0) * (x - x0) / (x1 - x0)
    } else {
        y0
    }
}

impl Recording {
    /// Video position (seconds) showing raw `gameTime` `t`, interpolated
    /// between the surrounding sync points. `None` when `t` is not recorded.
    pub fn video_at(&self, t: f64) -> Option<f64> {
        let (first, last) = (self.sync.first()?, self.sync.last()?);
        if t < first.game_time - EXTRAPOLATE || t > last.game_time + EXTRAPOLATE {
            return None;
        }
        let i = self.sync.partition_point(|p| p.game_time <= t);
        let v = match i {
            0 => first.video_s + (t - first.game_time),
            n if n == self.sync.len() => last.video_s + (t - last.game_time),
            _ => {
                let (a, b) = (self.sync[i - 1], self.sync[i]);
                lerp(t, a.game_time, b.game_time, a.video_s, b.video_s)
            }
        };
        Some(v.max(0.0))
    }

    /// Raw `gameTime` shown at video position `v` seconds.
    pub fn game_time_at(&self, v: f64) -> Option<f64> {
        if !v.is_finite() {
            return None;
        }
        // Sync points are sorted by game time; video time rises with it.
        let i = self.sync.partition_point(|p| p.video_s <= v);
        let (first, last) = (self.sync.first()?, self.sync.last()?);
        Some(match i {
            0 => first.game_time - (first.video_s - v),
            n if n == self.sync.len() => last.game_time + (v - last.video_s),
            _ => {
                let (a, b) = (self.sync[i - 1], self.sync[i]);
                lerp(v, a.video_s, b.video_s, a.game_time, b.game_time)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "jungle-clear-recording-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A minimal synthetic recording: no player data, video file empty.
    fn write_recording(root: &Path, id: &str, started_at: &str, timeline: &str) -> PathBuf {
        let dir = root.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("recording.json"),
            format!(
                r#"{{"id":"{id}","startedAt":"{started_at}","status":"ready","durationMs":10000,
                "source":"jungle-clear","extra":1}}"#
            ),
        )
        .unwrap();
        fs::write(dir.join("timeline.json"), timeline).unwrap();
        fs::write(dir.join("video.mp4"), b"").unwrap();
        dir
    }

    /// Timeline sampled every 0.5 s with video 0.7 s behind game time.
    fn timeline(until: f64) -> String {
        let mut points = Vec::new();
        let mut t = 1.0;
        while t <= until {
            points.push(format!(
                r#"{{"videoMs":{},"gameTime":{t},"gold":500,"level":1}}"#,
                (t - 0.7) * 1000.0
            ));
            t += 0.5;
        }
        format!("[{}]", points.join(","))
    }

    #[test]
    fn parses_utc_timestamps() {
        assert_eq!(parse_utc_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_utc_ms("2026-11-29T04:30:09.080Z"),
            Some(1_795_926_609_080)
        );
        assert_eq!(
            parse_utc_ms("2024-02-29T00:00:01.5Z"),
            Some(1_709_164_801_500)
        );
        assert_eq!(parse_utc_ms("2026-11-29 04:30:09"), None);
        assert_eq!(parse_utc_ms("2026-13-01T00:00:00Z"), None);
    }

    #[test]
    fn loads_and_interpolates() {
        let root = temp_dir("load");
        write_recording(&root, "a", "2026-11-29T04:30:09.080Z", &timeline(60.0));
        let rec = load(&root.join("a")).unwrap();
        assert_eq!(rec.started_at_ms, 1_795_926_609_080);
        assert_eq!(rec.duration_ms, 10_000);
        let v = rec.video_at(30.25).unwrap();
        assert!((v - 29.55).abs() < 1e-9, "{v}");
        let g = rec.game_time_at(v).unwrap();
        assert!((g - 30.25).abs() < 1e-9, "{g}");
        // Slightly outside the synced range extrapolates; far outside is unknown.
        assert!((rec.video_at(0.5).unwrap() - 0.0).abs() < 1e-9);
        assert_eq!(rec.video_at(200.0), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unreadable_recordings_are_skipped() {
        let root = temp_dir("broken");
        write_recording(&root, "good", "2026-11-29T04:30:09Z", &timeline(20.0));
        write_recording(&root, "bad-timeline", "2026-11-29T04:30:09Z", "{oops");
        // One point cannot map game time to the video.
        write_recording(&root, "one-point", "2026-11-29T04:30:09Z", &timeline(1.0));
        let no_video = write_recording(&root, "no-video", "2026-11-29T04:30:09Z", &timeline(20.0));
        fs::remove_file(no_video.join("video.mp4")).unwrap();
        fs::create_dir_all(root.join("empty")).unwrap();
        fs::write(root.join("stray.json"), "{}").unwrap();
        let found: Vec<String> = scan(&root).into_iter().map(|r| r.id).collect();
        assert_eq!(found, ["good"]);
        assert!(scan(&root.join("missing")).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unfinished_recording_is_read_as_far_as_it_goes() {
        let root = temp_dir("status");
        let dir = write_recording(&root, "rec", "2026-11-29T04:30:09Z", &timeline(20.0));
        let meta = fs::read_to_string(dir.join("recording.json")).unwrap();
        // Being made, or cut off by a crash: no duration yet.
        fs::write(
            dir.join("recording.json"),
            meta.replace(r#""ready""#, r#""recording""#)
                .replace(r#""durationMs":10000,"#, ""),
        )
        .unwrap();
        let rec = load(&dir).unwrap();
        // The duration is the last synced video position.
        assert_eq!(rec.duration_ms, 19_300);
        fs::remove_dir_all(root).unwrap();
    }
}
