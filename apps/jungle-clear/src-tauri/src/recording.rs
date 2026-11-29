//! Reads the recordings the LoL Guide app saves under `<Videos>/LoL Guide/<id>/`.
//!
//! LoL Guide's file layout is private and may change, so every assumption
//! about it lives in this module. Anything unreadable is skipped: a trial
//! without a readable recording simply has no recording.
//!
//! Only `recording.json` and `timeline.json` are read. `telemetry.ndjson`
//! carries the same `gameTime`/`videoMs` pairs plus the whole Live Client
//! Data payload (Riot IDs included) and can be hundreds of MB, so it is not.
//!
//! Format seen in LoL Guide recordings from 2026-11:
//! - `recording.json`: `id`, `startedAt` (UTC, RFC 3339 with `Z`),
//!   `durationMs`, `status` (`"ready"` when finished) and `markers`
//!   (`gameTime` seconds + `videoMs` milliseconds; no camp kills).
//! - `timeline.json`: an array sampled about every 0.5 s with `videoMs`
//!   (milliseconds into `video.mp4`), `gameTime` (seconds, the same raw clock
//!   as the Live Client Data API, so practice-tool resets do not rewind it)
//!   `gold` (current gold) and `level`.
//! - `video.mp4` next to them.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Folder name under the user's video directory.
pub const ROOT_DIR_NAME: &str = "LoL Guide";

/// A gold increase at least this large counts as a possible camp kill when
/// matching a trial to a recording (passive gold is ~1 per 0.5 s sample).
const KILL_GOLD: f64 = 5.0;
/// How far (game seconds) a recorded gold increase may be from a trial's kill.
const KILL_TOLERANCE: f64 = 1.0;
/// Share of a trial's kills that must line up with the recording's gold.
const MIN_KILL_SHARE: f64 = 0.75;
/// How far (game seconds) from a trial's start the recording must show a
/// fresh start (level 1, starting gold).
const START_TOLERANCE: f64 = 1.5;
/// Most gold a fresh start shows (500 plus a little passive gold).
const START_GOLD: f64 = 510.0;
/// How far (game seconds) outside the synced range a time may be extrapolated.
const EXTRAPOLATE: f64 = 5.0;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecordingFile {
    id: String,
    started_at: String,
    #[serde(default)]
    duration_ms: Option<f64>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    markers: Vec<SyncFile>,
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

/// Reads every finished recording under `root`. Unreadable ones are skipped.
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
pub fn load(dir: &Path) -> Option<Recording> {
    let meta: RecordingFile =
        serde_json::from_str(&fs::read_to_string(dir.join("recording.json")).ok()?).ok()?;
    if meta.status.as_deref().is_some_and(|s| s != "ready") {
        return None;
    }
    let video = dir.join("video.mp4");
    if !video.is_file() {
        return None;
    }
    let timeline = fs::read_to_string(dir.join("timeline.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<SyncFile>>(&t).ok())
        .filter(|t| t.len() >= 2);
    let points = timeline.unwrap_or(meta.markers);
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

    fn covers(&self, from: f64, to: f64) -> bool {
        match (self.sync.first(), self.sync.last()) {
            (Some(a), Some(b)) => {
                a.game_time - KILL_TOLERANCE <= from && to <= b.game_time + KILL_TOLERANCE
            }
            _ => false,
        }
    }

    /// Whether the recording shows a fresh start (game start or practice-tool
    /// reset) near `t`. True when the timeline has no gold or level to tell.
    fn starts_fresh(&self, t: f64) -> bool {
        let near: Vec<&SyncPoint> = self
            .sync
            .iter()
            .filter(|p| (p.game_time - t).abs() <= START_TOLERANCE)
            .collect();
        if near.iter().all(|p| p.gold.is_none() && p.level.is_none()) {
            // Also true when the trial started just before the recording did.
            return true;
        }
        near.iter()
            .any(|p| p.level.is_none_or(|l| l <= 1.0) && p.gold.is_none_or(|g| g <= START_GOLD))
    }

    /// Share of `kills` that have a recorded gold increase nearby.
    fn kill_share(&self, kills: &[f64]) -> f64 {
        let gains: Vec<f64> = self
            .sync
            .windows(2)
            .filter_map(|w| match (w[0].gold, w[1].gold) {
                (Some(a), Some(b)) if b - a >= KILL_GOLD => Some(w[1].game_time),
                _ => None,
            })
            .collect();
        if kills.is_empty() {
            return 0.0;
        }
        let hits = kills
            .iter()
            .filter(|&&k| gains.iter().any(|&g| (g - k).abs() <= KILL_TOLERANCE))
            .count();
        hits as f64 / kills.len() as f64
    }
}

/// Picks the recording of a trial.
///
/// `not_before_ms` is a wall-clock time the trial cannot precede (the app
/// launch; the recording must end after it). `started_at` and `kills` are
/// raw `gameTime` values. The recording must contain the kills, show a fresh
/// start at `started_at`, and its gold must rise at most of the kills; the
/// best such recording wins, the earlier one on a tie.
pub fn find_for_trial<'a>(
    recordings: &'a [Recording],
    not_before_ms: Option<u64>,
    started_at: f64,
    kills: &[f64],
) -> Option<&'a Recording> {
    let (Some(&first), Some(&last)) = (kills.first(), kills.last()) else {
        return None;
    };
    let mut best: Option<(&Recording, f64)> = None;
    for r in recordings {
        let ends = r.started_at_ms + r.duration_ms;
        if not_before_ms.is_some_and(|nb| ends + 60_000 < nb)
            || !r.covers(first, last)
            || !r.starts_fresh(started_at)
        {
            continue;
        }
        let share = r.kill_share(kills);
        if share >= MIN_KILL_SHARE && best.is_none_or(|(_, s)| share > s) {
            best = Some((r, share));
        }
    }
    best.map(|(r, _)| r)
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
                "markers":[{{"id":"x","kind":"system","gameTime":0.01,"videoMs":0}}],"extra":1}}"#
            ),
        )
        .unwrap();
        fs::write(dir.join("timeline.json"), timeline).unwrap();
        fs::write(dir.join("video.mp4"), b"").unwrap();
        dir
    }

    /// Timeline sampled every 0.5 s with video 0.7 s behind game time and
    /// +100 gold jumps at the given game times. Each jump adds a level.
    fn timeline(until: f64, jumps: &[f64]) -> String {
        let mut points = Vec::new();
        let (mut gold, mut level) = (500.0, 1);
        let mut t = 1.0;
        while t <= until {
            if jumps.iter().any(|&j| (j - t).abs() < 0.25) {
                gold += 100.0;
                level += 1;
            }
            points.push(format!(
                r#"{{"videoMs":{},"gameTime":{t},"gold":{gold},"cs":0,"level":{level}}}"#,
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
        write_recording(&root, "a", "2026-11-29T04:30:09.080Z", &timeline(60.0, &[]));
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
        write_recording(&root, "good", "2026-11-29T04:30:09Z", &timeline(20.0, &[]));
        // Broken timeline falls back to the markers, which have one point only.
        write_recording(&root, "bad-timeline", "2026-11-29T04:30:09Z", "{oops");
        let no_video = write_recording(&root, "no-video", "2026-11-29T04:30:09Z", "[]");
        fs::remove_file(no_video.join("video.mp4")).unwrap();
        fs::create_dir_all(root.join("empty")).unwrap();
        fs::write(root.join("stray.json"), "{}").unwrap();
        let found: Vec<String> = scan(&root).into_iter().map(|r| r.id).collect();
        assert_eq!(found, ["good"]);
        assert!(scan(&root.join("missing")).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unfinished_recording_is_skipped() {
        let root = temp_dir("status");
        let dir = write_recording(&root, "rec", "2026-11-29T04:30:09Z", &timeline(20.0, &[]));
        let meta = fs::read_to_string(dir.join("recording.json")).unwrap();
        fs::write(
            dir.join("recording.json"),
            meta.replace(r#""ready""#, r#""recording""#),
        )
        .unwrap();
        assert_eq!(load(&dir), None);
        fs::remove_dir_all(root).unwrap();
    }

    fn rec(id: &str, start_ms: u64, until: f64, jumps: &[f64]) -> Recording {
        let root = temp_dir(id);
        write_recording(&root, id, "1970-01-01T00:00:00Z", &timeline(until, jumps));
        let mut r = load(&root.join(id)).unwrap();
        r.started_at_ms = start_ms;
        r.duration_ms = (until * 1000.0) as u64;
        fs::remove_dir_all(root).unwrap();
        r
    }

    #[test]
    fn matches_trial_by_game_time_and_gold() {
        let kills = [78.5, 99.5, 121.5];
        let recordings = [
            // Covers the time range but its gold rose elsewhere.
            rec("other", 1_000_000, 300.0, &[60.0, 150.0]),
            rec("this", 2_000_000, 300.0, &[78.5, 99.5, 122.0]),
            // Too short to contain the trial.
            rec("short", 3_000_000, 100.0, &[78.5, 99.5]),
        ];
        let found = find_for_trial(&recordings, None, 0.3, &kills).map(|r| r.id.as_str());
        assert_eq!(found, Some("this"));
        // Ended before the app was launched.
        assert_eq!(
            find_for_trial(&recordings, Some(10_000_000), 0.3, &kills),
            None
        );
        // No gold lines up.
        assert_eq!(find_for_trial(&recordings, None, 0.3, &[200.0]), None);
        // The gold lines up, but the recording shows level 4 where the trial
        // began, so the trial was a different game.
        assert_eq!(find_for_trial(&recordings, None, 90.0, &[99.5]), None);
    }
}
