//! Reviewing a trial on its recording: finding the recording, where to seek
//! for each camp, and the marks (attack start / leave start) the user sets
//! while watching. Marks and the matched recording are saved on the trial.

use std::path::PathBuf;
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::compare::{SplitRow, trial_rows};
use crate::model::{Camp, Mark, MarkKind, Reference, Trial, TrialStatus};
use crate::recording::{self, Recording};

/// Seconds of video before a kill that a row click seeks to.
pub const LEAD_BEFORE_KILL: f64 = 5.0;
/// Seconds of video before the fight starts that a row click seeks to.
pub const LEAD_BEFORE_FIGHT: f64 = 1.0;
/// Seconds of video before the trial starts that choosing the trial seeks to.
pub const LEAD_BEFORE_START: f64 = 1.0;
const LIST_LEN: usize = 50;

/// One camp of the review table: the split-table row (the same one the
/// trial history shows) plus what the recording adds. Times are in-game
/// (since the trial began).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReviewRow {
    #[serde(flatten)]
    pub split: SplitRow,
    /// Video seconds a click on the row seeks to.
    pub seek: Option<f64>,
    /// Detected start of taking damage (`split.hit` is the attack-start mark
    /// when there is one).
    pub detected_hit: Option<f64>,
    pub attack_start: Option<f64>,
    pub leave_start: Option<f64>,
}

pub fn review_rows(
    camps: &[Camp],
    trial: &Trial,
    reference: Option<&Reference>,
    recording: Option<&Recording>,
) -> Vec<ReviewRow> {
    let rel = |t: f64| t - trial.started_at;
    let starts = trial.fight_starts();
    trial_rows(camps, trial, reference)
        .into_iter()
        .enumerate()
        .map(|(i, split)| {
            let kill = trial.kills.get(i).copied();
            let start = starts.get(i).copied().flatten();
            // Seek a little before the fight, or a few seconds before the kill.
            let from = [
                start.map(|s| s - LEAD_BEFORE_FIGHT),
                kill.map(|k| k - LEAD_BEFORE_KILL),
            ]
            .into_iter()
            .flatten()
            .reduce(f64::min);
            ReviewRow {
                split,
                seek: recording.zip(from).and_then(|(r, t)| r.video_at(t)),
                detected_hit: trial.hits.get(i).copied().flatten().map(rel),
                attack_start: trial.mark(MarkKind::AttackStart, i).map(rel),
                leave_start: trial.mark(MarkKind::LeaveStart, i).map(rel),
            }
        })
        .collect()
}

/// Where a trial lies in its recording, in video seconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct TrialSpan {
    /// Where choosing the trial seeks to: a little before `start`, not below 0.
    pub seek: f64,
    /// The trial's start (game start or practice-tool reset).
    pub start: f64,
    /// Where the trial ends: the last kill of a completed trial, else the next
    /// trial's start (the reset that aborted it) or, without one, the last kill.
    /// `None` when that time is not in the recording.
    pub end: Option<f64>,
}

/// Raw `gameTime` the trial after `trial` in `trials` (store order) started
/// at, if it is in the same game: `gameTime` does not rewind on a reset.
pub fn next_start(trials: &[Trial], trial: &Trial) -> Option<f64> {
    let i = trials.iter().position(|t| t.id == trial.id)?;
    trials
        .get(i + 1)
        .map(|t| t.started_at)
        .filter(|&s| s > trial.started_at)
}

pub fn trial_span(
    trial: &Trial,
    next_start: Option<f64>,
    recording: &Recording,
) -> Option<TrialSpan> {
    let start = recording.video_at(trial.started_at)?;
    let last_kill = trial.kills.last().copied();
    let end = match trial.status {
        TrialStatus::Completed => last_kill,
        _ => next_start.or(last_kill),
    };
    Some(TrialSpan {
        seek: (start - LEAD_BEFORE_START).max(0.0),
        start,
        end: end.and_then(|t| recording.video_at(t)),
    })
}

/// Recordings, read once and kept until the user asks to read them again.
#[derive(Default)]
pub struct ReviewState {
    recordings: Option<Vec<Recording>>,
}

fn recordings_dir(handle: &AppHandle) -> Option<PathBuf> {
    handle
        .path()
        .video_dir()
        .ok()
        .map(|d| d.join(recording::ROOT_DIR_NAME))
}

impl ReviewState {
    fn recordings(&mut self, handle: &AppHandle) -> &[Recording] {
        self.recordings.get_or_insert_with(|| {
            recordings_dir(handle)
                .map(|d| recording::scan(&d))
                .unwrap_or_default()
        })
    }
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
    recording: Option<RecordingView>,
    rows: Vec<ReviewRow>,
    span: Option<TrialSpan>,
    /// The reference the rows are compared against: the one selected for the
    /// trial's route, as in the trial history.
    reference_name: Option<String>,
    /// Where recordings were looked for, to explain a missing one.
    recordings_dir: Option<PathBuf>,
}

type Apps<'a> = State<'a, Mutex<crate::App>>;
type Reviewing<'a> = State<'a, Mutex<ReviewState>>;

/// Finished trials of every route, newest first.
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

/// Runs `f` on a finished trial and its recording (found and linked here if
/// needed), saves the store if anything changed, and returns the review.
fn with_trial(
    handle: &AppHandle,
    app: &Apps,
    state: &Reviewing,
    trial_id: u64,
    f: impl FnOnce(&mut Trial, Option<&Recording>) -> Result<(), String>,
) -> Result<ReviewView, String> {
    let mut state = state.lock().map_err(|e| e.to_string())?;
    // Read the recordings before taking the app lock so polling is not held up.
    let recordings = state.recordings(handle);
    let mut app = app.lock().map_err(|e| e.to_string())?;
    let trial = app
        .store
        .trials
        .iter_mut()
        .find(|t| t.id == trial_id)
        .ok_or("試行が見つかりません")?;
    if trial.status == TrialStatus::InProgress {
        return Err("計測中の試行は見直せません".into());
    }
    let before = trial.clone();
    // A linked recording that is gone is looked for again. Trial ids start
    // at the app's launch time in ms (see `App::new`), which bounds the time.
    let recording = trial
        .recording
        .as_ref()
        .and_then(|id| recordings.iter().find(|r| &r.id == id))
        .or_else(|| {
            recording::find_for_trial(recordings, Some(trial.id), trial.started_at, &trial.kills)
        });
    if let Some(r) = recording {
        trial.recording = Some(r.id.clone());
    }
    f(trial, recording)?;
    let trial = trial.clone();
    if trial != before {
        app.save();
    }
    let next = next_start(&app.store.trials, &trial);
    let camps = app
        .store
        .route(&trial.route_id)
        .map(|r| r.camps)
        .unwrap_or_default();
    let reference = app.store.active_reference(&trial.route_id);
    Ok(ReviewView {
        trial_id,
        rows: review_rows(&camps, &trial, reference, recording),
        reference_name: reference.map(|r| r.name.clone()),
        span: recording.and_then(|r| trial_span(&trial, next, r)),
        recording: recording.map(|r| RecordingView {
            id: r.id.clone(),
            video_path: r.video.clone(),
            started_at_ms: r.started_at_ms,
        }),
        recordings_dir: recordings_dir(handle),
    })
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
    with_trial(&handle, &app, &state, trial_id, |_, _| Ok(()))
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
    with_trial(&handle, &app, &state, trial_id, |trial, recording| {
        let game_time = recording
            .ok_or("この試行の録画が見つかっていません")?
            .game_time_at(video_s)
            .ok_or("録画の位置をゲーム時刻にできません")?;
        trial.set_mark(Mark { kind, game_time });
        Ok(())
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
    with_trial(&handle, &app, &state, trial_id, |trial, _| {
        trial.marks.pop();
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::SyncPoint;

    fn trial(marks: Vec<Mark>) -> Trial {
        Trial {
            id: 1,
            route_id: "blue-6".into(),
            started_at: 100.0,
            kills: vec![180.0, 200.0],
            hits: vec![Some(157.0), None],
            status: TrialStatus::Completed,
            marks,
            recording: None,
        }
    }

    fn recording() -> Recording {
        let point = |game_time: f64| SyncPoint {
            game_time,
            video_s: game_time - 0.7,
            gold: None,
            level: None,
        };
        Recording {
            id: "r".into(),
            video: PathBuf::from("video.mp4"),
            started_at_ms: 0,
            duration_ms: 400_000,
            sync: vec![point(1.0), point(400.0)],
        }
    }

    #[test]
    fn span_runs_from_the_start_to_the_end_or_the_next_start() {
        let rec = recording();
        // Completed: from the start (100 raw, 99.3 video) to the last kill.
        let done = trial(Vec::new());
        let span = trial_span(&done, Some(250.0), &rec).unwrap();
        assert!((span.start - 99.3).abs() < 1e-9);
        assert!((span.seek - 98.3).abs() < 1e-9);
        assert!(close(span.end, 199.3));

        // Aborted by a reset: up to the next trial's start.
        let aborted = Trial {
            status: TrialStatus::Aborted,
            ..trial(Vec::new())
        };
        assert!(close(
            trial_span(&aborted, Some(250.0), &rec).unwrap().end,
            249.3
        ));
        assert!(close(trial_span(&aborted, None, &rec).unwrap().end, 199.3));

        // Never seeks before the video's start.
        let early = Trial {
            started_at: 1.2,
            ..trial(Vec::new())
        };
        assert_eq!(trial_span(&early, None, &rec).unwrap().seek, 0.0);
        // A start outside the recording gives no span; an end outside it no end.
        let outside = Trial {
            started_at: 500.0,
            ..trial(Vec::new())
        };
        assert_eq!(trial_span(&outside, None, &rec), None);
        assert_eq!(trial_span(&aborted, Some(900.0), &rec).unwrap().end, None);
    }

    #[test]
    fn next_start_is_the_following_trial_of_the_same_game() {
        let t = |id, started_at| Trial {
            id,
            started_at,
            ..trial(Vec::new())
        };
        let trials = [t(1, 100.0), t(2, 260.0), t(3, 5.0)];
        assert_eq!(next_start(&trials, &trials[0]), Some(260.0));
        // The next trial began at a lower gameTime, so it is another game.
        assert_eq!(next_start(&trials, &trials[1]), None);
        assert_eq!(next_start(&trials, &trials[2]), None);
    }

    fn close(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-9)
    }

    #[test]
    fn rows_use_marks_before_hits_and_seek_before_the_fight() {
        let camps = [Camp::Blue, Camp::Gromp, Camp::Wolves];
        let plain = review_rows(&camps, &trial(Vec::new()), None, Some(&recording()));
        assert!(close(plain[0].split.kill, 80.0));
        assert!(close(plain[0].detected_hit, 57.0));
        // Blue spawns at 0:55, so travel is 2 s and the fight 23 s.
        assert!(close(plain[0].split.travel, 2.0));
        assert!(close(plain[0].split.fight, 23.0));
        // One second before the hit at 157 (raw), in video time.
        assert!(close(plain[0].seek, 155.3));
        // No hit: five seconds before the kill at 200.
        assert!(close(plain[1].seek, 194.3));
        assert_eq!(plain[1].split.travel, None);
        assert_eq!(plain[2].split.kill, None);
        assert_eq!(plain[2].seek, None);
        assert_eq!(
            review_rows(&camps, &trial(Vec::new()), None, None)[0].seek,
            None
        );

        let marked = trial(vec![
            Mark {
                kind: MarkKind::AttackStart,
                game_time: 156.0,
            },
            Mark {
                kind: MarkKind::LeaveStart,
                game_time: 181.0,
            },
            Mark {
                kind: MarkKind::AttackStart,
                game_time: 185.0,
            },
        ]);
        let rows = review_rows(&camps, &marked, None, Some(&recording()));
        assert!(close(rows[0].attack_start, 56.0));
        assert!(close(rows[0].detected_hit, 57.0));
        assert!(close(rows[0].split.travel, 1.0));
        assert!(close(rows[0].split.fight, 24.0));
        assert!(close(rows[1].leave_start, 81.0));
        assert!(close(rows[1].split.travel, 5.0));
        assert!(close(rows[1].split.fight, 15.0));
        assert!(close(rows[1].seek, 183.3));
    }

    #[test]
    fn rows_compare_against_the_reference_like_the_history() {
        let camps = [Camp::Blue, Camp::Gromp, Camp::Wolves];
        let reference = Reference {
            id: "ref".into(),
            route_id: "blue-6".into(),
            name: "お手本".into(),
            kills: vec![78.0, 96.0, 120.0],
            fight_starts: vec![Some(56.0), None, None],
        };
        let t = trial(Vec::new());
        let rows = review_rows(&camps, &t, Some(&reference), Some(&recording()));
        let splits = trial_rows(&camps, &t, Some(&reference));
        assert_eq!(
            rows.iter().map(|r| r.split.clone()).collect::<Vec<_>>(),
            splits
        );
        assert!(close(rows[0].split.total_delta, 2.0));
        assert!(close(rows[1].split.total_delta, 4.0));
        assert!(close(rows[0].split.travel_delta, 1.0));
        assert_eq!(rows[2].split.total_delta, None);
    }
}
