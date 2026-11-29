//! Reviewing a trial against its recording: finding the recording, where to
//! seek for each camp, and the marks (attack start / leave start) the user
//! sets while watching.
//!
//! Marks live in their own file (`reviews.json` next to `store.json`), keyed
//! by trial id, so this does not touch the store format.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::model::{Camp, Trial, TrialStatus};
use crate::recording::{self, Recording};

/// Seconds of video before a kill that a row click seeks to.
pub const LEAD_BEFORE_KILL: f64 = 5.0;
const LIST_LEN: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkKind {
    /// First auto attack on the camp.
    AttackStart,
    /// Started walking away from the previous camp.
    LeaveStart,
}

/// `game_time` is raw `gameTime`, like `Trial::kills`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub kind: MarkKind,
    pub game_time: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrialReview {
    pub trial_id: u64,
    /// The LoL Guide recording matched to the trial.
    pub recording_id: Option<String>,
    /// In the order they were set.
    pub marks: Vec<Mark>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reviews {
    pub trials: Vec<TrialReview>,
}

impl Reviews {
    /// A missing file is empty; an unreadable one is moved to `<name>.broken`.
    pub fn load(path: &Path) -> Reviews {
        let Ok(text) = fs::read_to_string(path) else {
            return Reviews::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|err| {
            eprintln!("{} is unreadable ({err}); starting empty", path.display());
            let _ = fs::rename(path, path.with_extension("json.broken"));
            Reviews::default()
        })
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(
            &tmp,
            serde_json::to_vec_pretty(self).map_err(io::Error::other)?,
        )?;
        fs::rename(tmp, path)
    }

    fn get(&self, trial_id: u64) -> Option<&TrialReview> {
        self.trials.iter().find(|r| r.trial_id == trial_id)
    }

    fn entry(&mut self, trial_id: u64) -> &mut TrialReview {
        if let Some(i) = self.trials.iter().position(|r| r.trial_id == trial_id) {
            return &mut self.trials[i];
        }
        self.trials.push(TrialReview {
            trial_id,
            ..TrialReview::default()
        });
        self.trials.last_mut().expect("just pushed")
    }
}

/// Index of the segment `t` falls in: segment `i` ends at `kills[i]`, and
/// `kills.len()` is the time after the last kill.
fn segment_of(kills: &[f64], t: f64) -> usize {
    kills.partition_point(|&k| k < t)
}

impl TrialReview {
    /// Sets a mark, replacing the same kind in the same segment.
    pub fn set_mark(&mut self, kills: &[f64], mark: Mark) {
        let seg = segment_of(kills, mark.game_time);
        self.marks
            .retain(|m| m.kind != mark.kind || segment_of(kills, m.game_time) != seg);
        self.marks.push(mark);
    }

    fn mark_in(&self, kills: &[f64], kind: MarkKind, seg: usize) -> Option<f64> {
        self.marks
            .iter()
            .find(|m| m.kind == kind && segment_of(kills, m.game_time) == seg)
            .map(|m| m.game_time)
    }
}

/// One camp of the review table. Times are in-game (since the trial began).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReviewRow {
    pub camp: Camp,
    pub kill: Option<f64>,
    /// Video seconds a click on the row seeks to.
    pub seek: Option<f64>,
    pub leave_start: Option<f64>,
    pub attack_start: Option<f64>,
    /// `attack_start - leave_start`.
    pub movement: Option<f64>,
    /// `kill - attack_start`.
    pub combat: Option<f64>,
}

pub fn review_rows(
    camps: &[Camp],
    trial: &Trial,
    review: Option<&TrialReview>,
    recording: Option<&Recording>,
) -> Vec<ReviewRow> {
    let rel = |t: f64| t - trial.started_at;
    camps
        .iter()
        .enumerate()
        .map(|(i, &camp)| {
            let kill = trial.kills.get(i).copied();
            let mark = |kind| review.and_then(|r| r.mark_in(&trial.kills, kind, i));
            let leave = mark(MarkKind::LeaveStart);
            let attack = mark(MarkKind::AttackStart);
            // Seek before the earliest thing worth seeing in this segment.
            let from = [attack, kill.map(|k| k - LEAD_BEFORE_KILL)]
                .into_iter()
                .flatten()
                .reduce(f64::min);
            ReviewRow {
                camp,
                kill: kill.map(rel),
                seek: recording.zip(from).and_then(|(r, t)| r.video_at(t - 1.0)),
                leave_start: leave.map(rel),
                attack_start: attack.map(rel),
                movement: leave.zip(attack).map(|(l, a)| a - l),
                combat: attack.zip(kill).map(|(a, k)| k - a),
            }
        })
        .collect()
}

/// Recordings cached after the first scan.
#[derive(Default)]
pub struct ReviewState {
    recordings: Option<Vec<Recording>>,
    reviews: Option<Reviews>,
}

impl ReviewState {
    fn recordings(&mut self, handle: &AppHandle) -> &[Recording] {
        self.recordings.get_or_insert_with(|| {
            handle
                .path()
                .video_dir()
                .map(|d| recording::scan(&d.join(recording::ROOT_DIR_NAME)))
                .unwrap_or_default()
        })
    }

    fn reviews(&mut self, path: &Path) -> &mut Reviews {
        self.reviews.get_or_insert_with(|| Reviews::load(path))
    }
}

fn reviews_path(handle: &AppHandle) -> Result<PathBuf, String> {
    Ok(handle
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("reviews.json"))
}

#[derive(Serialize)]
pub struct TrialSummary {
    id: u64,
    route_name: String,
    status: TrialStatus,
    kills: usize,
    camps: usize,
    last_kill: Option<f64>,
}

#[derive(Serialize)]
pub struct RecordingView {
    id: String,
    video_path: PathBuf,
    started_at_ms: u64,
}

#[derive(Serialize)]
pub struct ReviewView {
    trial_id: u64,
    route_name: String,
    status: TrialStatus,
    recording: Option<RecordingView>,
    rows: Vec<ReviewRow>,
    /// Where the video folder was looked for, to explain a missing recording.
    recordings_dir: Option<PathBuf>,
}

type Apps<'a> = State<'a, Mutex<crate::App>>;
type Reviewing<'a> = State<'a, Mutex<ReviewState>>;

/// Recent trials of every route, newest first.
#[tauri::command]
pub fn review_trials(app: Apps) -> Result<Vec<TrialSummary>, String> {
    let app = app.lock().map_err(|e| e.to_string())?;
    let store = &app.store;
    Ok(store
        .trials
        .iter()
        .rev()
        .filter(|t| !t.kills.is_empty() && t.status != TrialStatus::InProgress)
        .take(LIST_LEN)
        .map(|t| {
            let route = store.route(&t.route_id);
            TrialSummary {
                id: t.id,
                route_name: route
                    .as_ref()
                    .map_or_else(|| t.route_id.clone(), |r| r.name.clone()),
                status: t.status,
                kills: t.kills.len(),
                camps: route.map_or(t.kills.len(), |r| r.camps.len()),
                last_kill: t.kills.last().map(|k| k - t.started_at),
            }
        })
        .collect())
}

fn build_view(
    handle: &AppHandle,
    app: &crate::App,
    state: &mut ReviewState,
    trial_id: u64,
) -> Result<ReviewView, String> {
    let trial = app
        .store
        .trials
        .iter()
        .find(|t| t.id == trial_id)
        .ok_or("試行が見つかりません")?
        .clone();
    let route = app.store.route(&trial.route_id);
    let camps = route.as_ref().map(|r| r.camps.clone()).unwrap_or_default();
    let path = reviews_path(handle)?;

    let linked = state
        .reviews(&path)
        .get(trial_id)
        .and_then(|r| r.recording_id.clone());
    let recordings = state.recordings(handle);
    // A linked recording that is gone (deleted, or no longer readable) is
    // looked for again. Trial ids start at the launch time in ms (see `App::new`).
    let recording = linked
        .and_then(|id| recordings.iter().find(|r| r.id == id))
        .or_else(|| {
            recording::find_for_trial(recordings, Some(trial.id), trial.started_at, &trial.kills)
        })
        .cloned();
    if let Some(r) = &recording {
        let reviews = state.reviews(&path);
        let entry = reviews.entry(trial_id);
        if entry.recording_id.as_deref() != Some(r.id.as_str()) {
            entry.recording_id = Some(r.id.clone());
            if let Err(err) = reviews.save(&path) {
                eprintln!("failed to save {}: {err}", path.display());
            }
        }
    }
    let review = state.reviews(&path).get(trial_id).cloned();
    Ok(ReviewView {
        trial_id,
        route_name: route.map_or(trial.route_id.clone(), |r| r.name),
        status: trial.status,
        rows: review_rows(&camps, &trial, review.as_ref(), recording.as_ref()),
        recording: recording.map(|r| RecordingView {
            id: r.id,
            video_path: r.video,
            started_at_ms: r.started_at_ms,
        }),
        recordings_dir: handle
            .path()
            .video_dir()
            .ok()
            .map(|d| d.join(recording::ROOT_DIR_NAME)),
    })
}

fn with_review(
    handle: &AppHandle,
    app: &Apps,
    state: &Reviewing,
    trial_id: u64,
    f: impl FnOnce(&mut ReviewState, &Trial, &Path) -> Result<(), String>,
) -> Result<ReviewView, String> {
    let mut state = state.lock().map_err(|e| e.to_string())?;
    // Scan before taking the app lock so the poll loop is not held up.
    state.recordings(handle);
    let app = app.lock().map_err(|e| e.to_string())?;
    let trial = app
        .store
        .trials
        .iter()
        .find(|t| t.id == trial_id)
        .ok_or("試行が見つかりません")?;
    f(&mut state, trial, &reviews_path(handle)?)?;
    build_view(handle, &app, &mut state, trial_id)
}

#[tauri::command]
pub fn review_open(
    handle: AppHandle,
    app: Apps,
    state: Reviewing,
    trial_id: u64,
    rescan: bool,
) -> Result<ReviewView, String> {
    if rescan {
        state.lock().map_err(|e| e.to_string())?.recordings = None;
    }
    with_review(&handle, &app, &state, trial_id, |_, _, _| Ok(()))
}

/// Sets a mark at video position `video_s` of the trial's recording.
#[tauri::command]
pub fn review_set_mark(
    handle: AppHandle,
    app: Apps,
    state: Reviewing,
    trial_id: u64,
    kind: MarkKind,
    video_s: f64,
) -> Result<ReviewView, String> {
    with_review(&handle, &app, &state, trial_id, |s, trial, path| {
        let id = s
            .reviews(path)
            .get(trial_id)
            .and_then(|r| r.recording_id.clone())
            .ok_or("この試行の録画が見つかっていません")?;
        let game_time = s
            .recordings(&handle)
            .iter()
            .find(|r| r.id == id)
            .and_then(|r| r.game_time_at(video_s))
            .ok_or("録画の位置をゲーム時刻にできません")?;
        let reviews = s.reviews(path);
        reviews
            .entry(trial_id)
            .set_mark(&trial.kills, Mark { kind, game_time });
        reviews.save(path).map_err(|e| e.to_string())
    })
}

/// Removes the most recently set mark.
#[tauri::command]
pub fn review_undo_mark(
    handle: AppHandle,
    app: Apps,
    state: Reviewing,
    trial_id: u64,
) -> Result<ReviewView, String> {
    with_review(&handle, &app, &state, trial_id, |s, _, path| {
        let reviews = s.reviews(path);
        if reviews.entry(trial_id).marks.pop().is_some() {
            reviews.save(path).map_err(|e| e.to_string())?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::SyncPoint;

    fn trial() -> Trial {
        Trial {
            id: 1,
            route_id: "blue-6".into(),
            started_at: 100.0,
            kills: vec![180.0, 200.0],
            status: TrialStatus::Completed,
        }
    }

    fn recording() -> Recording {
        Recording {
            id: "r".into(),
            video: PathBuf::from("video.mp4"),
            started_at_ms: 0,
            duration_ms: 400_000,
            sync: vec![
                SyncPoint {
                    game_time: 0.0,
                    video_s: 0.7,
                    gold: None,
                    level: None,
                },
                SyncPoint {
                    game_time: 400.0,
                    video_s: 400.7,
                    gold: None,
                    level: None,
                },
            ],
        }
    }

    #[test]
    fn marks_replace_within_a_segment() {
        let kills = [180.0, 200.0];
        let mut r = TrialReview::default();
        let mark = |kind, game_time| Mark { kind, game_time };
        r.set_mark(&kills, mark(MarkKind::AttackStart, 170.0));
        r.set_mark(&kills, mark(MarkKind::AttackStart, 172.0));
        r.set_mark(&kills, mark(MarkKind::LeaveStart, 181.0));
        r.set_mark(&kills, mark(MarkKind::AttackStart, 190.0));
        assert_eq!(
            r.marks,
            [
                mark(MarkKind::AttackStart, 172.0),
                mark(MarkKind::LeaveStart, 181.0),
                mark(MarkKind::AttackStart, 190.0),
            ]
        );
    }

    #[test]
    fn rows_split_movement_and_combat_and_seek_before_the_fight() {
        let review = TrialReview {
            trial_id: 1,
            recording_id: Some("r".into()),
            marks: vec![
                Mark {
                    kind: MarkKind::AttackStart,
                    game_time: 170.0,
                },
                Mark {
                    kind: MarkKind::LeaveStart,
                    game_time: 181.0,
                },
                Mark {
                    kind: MarkKind::AttackStart,
                    game_time: 190.0,
                },
            ],
        };
        let camps = [Camp::Blue, Camp::Gromp, Camp::Wolves];
        let rows = review_rows(&camps, &trial(), Some(&review), Some(&recording()));
        assert_eq!(rows[0].kill, Some(80.0));
        assert_eq!(rows[0].attack_start, Some(70.0));
        assert_eq!(rows[0].combat, Some(10.0));
        assert_eq!(rows[0].movement, None);
        // Attack start is earlier than kill - 5 s, so seek one second before it.
        assert!((rows[0].seek.unwrap() - 169.7).abs() < 1e-9);
        assert_eq!(rows[1].movement, Some(9.0));
        assert_eq!(rows[1].combat, Some(10.0));
        // No marks: five seconds plus one before the kill.
        let plain = review_rows(&camps, &trial(), None, Some(&recording()));
        assert!((plain[1].seek.unwrap() - 194.7).abs() < 1e-9);
        assert_eq!(plain[2].kill, None);
        assert_eq!(plain[2].seek, None);
        assert_eq!(review_rows(&camps, &trial(), None, None)[0].seek, None);
    }

    #[test]
    fn reviews_round_trip_and_tolerate_garbage() {
        let dir = std::env::temp_dir().join(format!("jungle-clear-reviews-{}", std::process::id()));
        let path = dir.join("reviews.json");
        let mut reviews = Reviews::default();
        reviews.entry(7).recording_id = Some("abc".into());
        reviews.save(&path).unwrap();
        assert_eq!(Reviews::load(&path), reviews);
        fs::write(&path, "{nope").unwrap();
        assert_eq!(Reviews::load(&path), Reviews::default());
        assert!(dir.join("reviews.json.broken").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
