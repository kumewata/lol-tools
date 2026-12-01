//! Reviewing a trial on its recording: finding the recording, where to seek
//! for each camp, and the marks (attack start / leave start) the user sets
//! while watching. Marks and the matched recording are saved on the trial.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::compare::{Breakdown, Loss, SplitRow, biggest_loss, breakdown, trial_rows};
use crate::migrate;
use crate::model::{Camp, MarkKind, Reference, Route, Trial, TrialStatus};
use crate::recording::{self, Recording};

/// Seconds of video before a kill that a row click seeks to.
pub const LEAD_BEFORE_KILL: f64 = 5.0;
/// Seconds of video before the fight starts that a row click seeks to.
pub const LEAD_BEFORE_FIGHT: f64 = 1.0;
/// Seconds of video before the previous kill that jumping to a travel loss
/// seeks to, to see the champion leave.
pub const LEAD_BEFORE_TRAVEL: f64 = 2.0;
/// Seconds of video before the leave-start mark that its time in the table
/// seeks to, to see the last attacks on the camp.
pub const LEAD_BEFORE_LEAVE: f64 = 2.0;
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
    /// Video seconds to watch the travel to this camp from: a little before
    /// the previous kill (the first camp's spawn for the first camp).
    pub travel_seek: Option<f64>,
    /// Video seconds to watch the fight from: a little before it starts.
    /// The own fight start in the table seeks here too.
    pub fight_seek: Option<f64>,
    /// Video seconds the own kill in the table seeks to: a few seconds before it.
    pub kill_seek: Option<f64>,
    /// Video seconds the own leave start in the table seeks to: a little before it.
    pub leave_seek: Option<f64>,
    /// Detected start of taking damage (`split.hit` is the attack-start mark
    /// when there is one).
    pub detected_hit: Option<f64>,
    /// Video seconds of the kill and of the attack-start mark, for telling
    /// which camp's segment the playback is in and where `A` would mark.
    pub kill_video: Option<f64>,
    pub attack_start_video: Option<f64>,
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
            let video = |t: Option<f64>| recording.zip(t).and_then(|(r, t)| r.video_at(t));
            let previous_kill = match i {
                0 => camps.first().map(|c| trial.started_at + c.first_spawn()),
                _ => trial.kills.get(i - 1).copied(),
            };
            ReviewRow {
                split,
                seek: video(from),
                travel_seek: video(previous_kill.map(|k| k - LEAD_BEFORE_TRAVEL)),
                fight_seek: video(start.map(|s| s - LEAD_BEFORE_FIGHT)),
                kill_seek: video(kill.map(|k| k - LEAD_BEFORE_KILL)),
                leave_seek: video(
                    trial
                        .mark(MarkKind::LeaveStart, i)
                        .map(|l| l - LEAD_BEFORE_LEAVE),
                ),
                detected_hit: trial.hits.get(i).copied().flatten().map(rel),
                kill_video: video(kill),
                attack_start_video: video(trial.mark(MarkKind::AttackStart, i)),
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

/// Smallest trial id that is a launch time in ms (2001-09-09). Trial ids start
/// at the app's launch time (see `App::new`); smaller ones carry no time.
const MIN_ID_MS: u64 = 1_000_000_000_000;

/// When a trial took place on the wall clock, in ms since the Unix epoch.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct TrialTime {
    /// The start or, when it was not saved, the earliest it can be.
    pub from_ms: u64,
    /// The latest the start can be (the start itself when known), `None`
    /// when nothing later bounds it.
    pub to_ms: Option<u64>,
    /// The start was not saved, so `from_ms`..`to_ms` is bounded from the
    /// app's launch and the other trials.
    pub estimated: bool,
    /// In-game seconds from the start to the last kill.
    pub length_s: Option<f64>,
}

/// Wall-clock start of `trial`: the saved one, or read off its recording.
fn known_start_ms(trial: &Trial, recordings: &[Recording]) -> Option<u64> {
    trial.started_at_ms.or_else(|| {
        let r = recording_of(trial, recordings)?;
        let v = r.video_at(trial.started_at)?;
        Some(r.started_at_ms + (v * 1000.0) as u64)
    })
}

/// When `trial` took place. A trial saved without its start is bounded:
/// it began after the app's launch (its id) and after every earlier trial in
/// `trials` (store order) whose start is known, and before every later one.
pub fn trial_time(trials: &[Trial], trial: &Trial, recordings: &[Recording]) -> Option<TrialTime> {
    let length_s = trial.kills.last().map(|k| k - trial.started_at);
    if let Some(ms) = known_start_ms(trial, recordings) {
        return Some(TrialTime {
            from_ms: ms,
            to_ms: Some(ms),
            estimated: false,
            length_s,
        });
    }
    let i = trials.iter().position(|t| t.id == trial.id)?;
    let launch = (trial.id >= MIN_ID_MS).then_some(trial.id);
    let from_ms = trials[..i]
        .iter()
        .filter_map(|t| known_start_ms(t, recordings))
        .chain(launch)
        .max()?;
    let to_ms = trials[i + 1..]
        .iter()
        .filter_map(|t| known_start_ms(t, recordings))
        .filter(|&ms| ms >= from_ms)
        .min();
    Some(TrialTime {
        from_ms,
        to_ms,
        estimated: true,
        length_s,
    })
}

/// The recordings closest to `at_ms`: the last one started at or before it
/// and the first one started after it.
pub fn nearby_recordings(
    recordings: &[Recording],
    at_ms: u64,
) -> (Option<&Recording>, Option<&Recording>) {
    let before = recordings
        .iter()
        .filter(|r| r.started_at_ms <= at_ms)
        .max_by_key(|r| r.started_at_ms);
    let after = recordings
        .iter()
        .filter(|r| r.started_at_ms > at_ms)
        .min_by_key(|r| r.started_at_ms);
    (before, after)
}

/// Recordings, read once and kept until the user asks to read them again or
/// the recorder starts or finishes one (`changes` moves on).
#[derive(Default)]
pub struct ReviewState {
    recordings: Option<Vec<Recording>>,
    /// `Recorder::changes`, and its value when `recordings` was read.
    changes: Arc<AtomicU64>,
    seen: u64,
}

/// `<Videos>/Jungle Lap`, where recordings are made and read. The first call
/// moves the folder the app used as Jungle Clear there.
pub fn recordings_dir(handle: &AppHandle) -> Option<PathBuf> {
    handle
        .path()
        .video_dir()
        .ok()
        .map(|d| migrate::recordings_root(&d, recording::ROOT_DIR_NAME))
}

/// Whether `id` can only name a folder directly under the recordings folder.
fn is_folder_name(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Adds to `recordings` the ones `wanted` names that it lacks but `root`
/// has: a trial is looked up by its own recording id, so a recording made
/// after the list was read is still found.
pub fn load_wanted<'a>(
    recordings: &mut Vec<Recording>,
    root: &Path,
    wanted: impl IntoIterator<Item = &'a str>,
) {
    let mut added = false;
    for id in wanted {
        if !is_folder_name(id) || recordings.iter().any(|r| r.id == id) {
            continue;
        }
        if let Some(r) = recording::load(&root.join(id)).filter(|r| r.id == id) {
            recordings.push(r);
            added = true;
        }
    }
    if added {
        recordings.sort_by_key(|r| r.started_at_ms);
    }
}

impl ReviewState {
    pub fn new(changes: Arc<AtomicU64>) -> Self {
        let seen = changes.load(Ordering::Acquire);
        Self {
            recordings: None,
            changes,
            seen,
        }
    }

    /// The recordings under `root`, read again when the recorder started or
    /// finished one, plus any of `wanted` (trials' recording ids) missing.
    fn refresh<'a>(
        &mut self,
        root: Option<&Path>,
        wanted: impl IntoIterator<Item = &'a str>,
    ) -> &[Recording] {
        let now = self.changes.load(Ordering::Acquire);
        if now != self.seen {
            self.seen = now;
            self.recordings = None;
        }
        let recordings = self
            .recordings
            .get_or_insert_with(|| root.map(recording::scan).unwrap_or_default());
        if let Some(root) = root {
            load_wanted(recordings, root, wanted);
        }
        recordings
    }
}

/// The recording ids the store's trials are linked to.
fn linked_ids(app: &Apps) -> Result<Vec<String>, String> {
    let app = app.lock().map_err(|e| e.to_string())?;
    Ok(app
        .store
        .trials
        .iter()
        .filter_map(|t| t.recording.clone())
        .collect())
}

#[derive(Serialize)]
pub struct TrialSummary {
    id: u64,
    route_name: String,
    status: TrialStatus,
    kills: usize,
    camps: usize,
    last_kill: Option<f64>,
    started_at_ms: Option<u64>,
}

#[derive(Serialize)]
pub struct RecordingView {
    id: String,
    video_path: PathBuf,
    started_at_ms: u64,
}

/// When a recording ran, to show around a trial that has none.
#[derive(Serialize)]
pub struct RecordingTimes {
    id: String,
    started_at_ms: u64,
    ended_at_ms: u64,
}

impl From<&Recording> for RecordingTimes {
    fn from(r: &Recording) -> Self {
        Self {
            id: r.id.clone(),
            started_at_ms: r.started_at_ms,
            ended_at_ms: r.started_at_ms + r.duration_ms,
        }
    }
}

/// The recordings just before and after a trial with no recording.
#[derive(Serialize)]
pub struct Nearby {
    before: Option<RecordingTimes>,
    after: Option<RecordingTimes>,
}

#[derive(Serialize)]
pub struct ReviewView {
    trial_id: u64,
    recording: Option<RecordingView>,
    rows: Vec<ReviewRow>,
    /// Where the most time was lost to the reference, if anywhere.
    loss: Option<Loss>,
    /// The overall delta split into travel and fight.
    breakdown: Option<Breakdown>,
    span: Option<TrialSpan>,
    /// The reference the rows are compared against: the one selected for the
    /// trial's route, as in the trial history.
    reference_name: Option<String>,
    /// Where recordings were looked for, to explain a missing one.
    recordings_dir: Option<PathBuf>,
    trial_time: Option<TrialTime>,
    /// Set when no recording was found: the ones around the trial's time.
    nearby: Option<Nearby>,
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
        .map(|t| trial_summary(t, store.route(&t.route_id)))
        .collect())
}

/// One line of the review picker. As in the trial history, a kill before its
/// camp spawned and every kill after it are left out.
fn trial_summary(t: &Trial, route: Option<Route>) -> TrialSummary {
    let kept = route
        .as_ref()
        .map_or(t.kills.len(), |r| t.spawned_kills(&r.camps));
    TrialSummary {
        id: t.id,
        route_name: route
            .as_ref()
            .map_or_else(|| t.route_id.clone(), |r| r.name.clone()),
        status: t.status,
        kills: kept,
        camps: route.map_or(t.kills.len(), |r| r.camps.len()),
        last_kill: t.kills[..kept].last().map(|k| k - t.started_at),
        started_at_ms: t.started_at_ms,
    }
}

/// The recording a trial was linked to when it started, if it is still
/// there. Trials from before this app recorded (linked to a LoL Guide
/// recording or to none) have none.
fn recording_of<'a>(trial: &Trial, recordings: &'a [Recording]) -> Option<&'a Recording> {
    let id = trial.recording.as_ref()?;
    recordings.iter().find(|r| &r.id == id)
}

/// Ids of the finished trials that have a recording, so the split tables
/// outside the review link their own times only where a recording can play
/// them.
#[tauri::command]
pub fn review_recorded(
    handle: AppHandle,
    app: Apps,
    state: Reviewing,
    rescan: bool,
) -> Result<Vec<u64>, String> {
    // Taken and let go before the review lock, which is held across the app lock.
    let wanted = linked_ids(&app)?;
    let mut state = state.lock().map_err(|e| e.to_string())?;
    if rescan {
        state.recordings = None;
    }
    let root = recordings_dir(&handle);
    let recordings = state.refresh(root.as_deref(), wanted.iter().map(String::as_str));
    let app = app.lock().map_err(|e| e.to_string())?;
    Ok(app
        .store
        .trials
        .iter()
        .filter(|t| !t.kills.is_empty() && t.status != TrialStatus::InProgress)
        .filter(|t| recording_of(t, recordings).is_some())
        .map(|t| t.id)
        .collect())
}

/// Runs `f` on a finished trial and its recording, saves the store if
/// anything changed, and returns the review.
fn with_trial(
    handle: &AppHandle,
    app: &Apps,
    state: &Reviewing,
    trial_id: u64,
    f: impl FnOnce(&mut Trial, &[Camp], Option<&Recording>) -> Result<(), String>,
) -> Result<ReviewView, String> {
    // Taken and let go before the review lock, which is held across the app lock.
    let wanted = linked_ids(app)?;
    let mut state = state.lock().map_err(|e| e.to_string())?;
    // Read the recordings before taking the app lock so polling is not held up.
    let root = recordings_dir(handle);
    let recordings = state.refresh(root.as_deref(), wanted.iter().map(String::as_str));
    let mut app = app.lock().map_err(|e| e.to_string())?;
    let index = app
        .store
        .trials
        .iter()
        .position(|t| t.id == trial_id)
        .ok_or("試行が見つかりません")?;
    let camps = app
        .store
        .route(&app.store.trials[index].route_id)
        .map(|r| r.camps)
        .unwrap_or_default();
    let trial = &mut app.store.trials[index];
    if trial.status == TrialStatus::InProgress {
        return Err("計測中の試行は見直せません".into());
    }
    let before = trial.clone();
    let recording = recording_of(trial, recordings);
    f(trial, &camps, recording)?;
    let trial = trial.clone();
    if trial != before {
        app.save();
    }
    let next = next_start(&app.store.trials, &trial);
    let time = trial_time(&app.store.trials, &trial, recordings);
    let nearby = match (recording, time) {
        (None, Some(time)) => {
            let (before, after) = nearby_recordings(recordings, time.from_ms);
            Some(Nearby {
                before: before.map(RecordingTimes::from),
                after: after.map(RecordingTimes::from),
            })
        }
        _ => None,
    };
    let reference = app.store.active_reference(&trial.route_id);
    let splits = trial_rows(&camps, &trial, reference);
    Ok(ReviewView {
        trial_id,
        loss: biggest_loss(&splits),
        breakdown: breakdown(&splits),
        rows: review_rows(&camps, &trial, reference, recording),
        reference_name: reference.map(|r| r.name.clone()),
        span: recording.and_then(|r| trial_span(&trial, next, r)),
        recording: recording.map(|r| RecordingView {
            id: r.id.clone(),
            video_path: r.video.clone(),
            started_at_ms: r.started_at_ms,
        }),
        recordings_dir: recordings_dir(handle),
        trial_time: time,
        nearby,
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
    with_trial(&handle, &app, &state, trial_id, |_, _, _| Ok(()))
}

/// Where a mark was set: the camp and the in-game time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct MarkSet {
    pub camp: Camp,
    pub at: f64,
}

#[derive(Serialize)]
pub struct MarkedView {
    #[serde(flatten)]
    pub view: ReviewView,
    pub marked: MarkSet,
}

/// Sets a mark at video position `video_s` of the trial's recording, on the
/// next camp when `next` is set (see `Trial::set_mark`).
#[tauri::command]
pub fn review_set_mark(
    handle: AppHandle,
    app: Apps,
    state: Reviewing,
    trial_id: u64,
    kind: MarkKind,
    video_s: f64,
    next: bool,
) -> Result<MarkedView, String> {
    let mut marked = None;
    let view = with_trial(
        &handle,
        &app,
        &state,
        trial_id,
        |trial, camps, recording| {
            let game_time = recording
                .ok_or("この試行の録画が見つかっていません")?
                .game_time_at(video_s)
                .ok_or("録画の位置をゲーム時刻にできません")?;
            let camp = trial.set_mark(kind, game_time, next, camps.len())?;
            marked = Some(MarkSet {
                camp: camps[camp],
                at: game_time - trial.started_at,
            });
            Ok(())
        },
    )?;
    Ok(MarkedView {
        view,
        marked: marked.ok_or("印を付けられませんでした")?,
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
    with_trial(&handle, &app, &state, trial_id, |trial, _, _| {
        trial.marks.pop();
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Mark, StartSource};
    use crate::recording::SyncPoint;

    #[test]
    fn picker_counts_only_kills_after_their_camp_spawned() {
        let red = crate::model::builtin_routes()
            .into_iter()
            .find(|r| r.id == "red-6");
        // An aborted red-start trial whose only kill came 40 s in, before
        // any camp is up.
        let early = Trial {
            route_id: "red-6".into(),
            kills: vec![140.0],
            hits: vec![None],
            status: TrialStatus::Aborted,
            ..trial(Vec::new())
        };
        let s = trial_summary(&early, red.clone());
        assert_eq!((s.kills, s.camps, s.last_kill), (0, 6, None));
        // Red at 1:20, then a kill 1:25 in: both after the spawn.
        let fine = Trial {
            kills: vec![180.0, 185.0],
            hits: vec![None, None],
            ..early
        };
        let s = trial_summary(&fine, red);
        assert_eq!((s.kills, s.last_kill), (2, Some(85.0)));
    }

    fn trial(marks: Vec<Mark>) -> Trial {
        Trial {
            id: 1,
            route_id: "blue-6".into(),
            started_at: 100.0,
            started_at_ms: None,
            kills: vec![180.0, 200.0],
            hits: vec![Some(157.0), None],
            status: TrialStatus::Completed,
            marks,
            recording: None,
            champion: None,
            excluded: false,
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

    fn rec_at(id: &str, started_at_ms: u64, duration_ms: u64) -> Recording {
        Recording {
            id: id.into(),
            started_at_ms,
            duration_ms,
            ..recording()
        }
    }

    #[test]
    fn nearby_recordings_are_the_last_before_and_the_first_after() {
        // Out of order on purpose.
        let recs = [
            rec_at("late", 9_000, 100),
            rec_at("a", 1_000, 100),
            rec_at("b", 3_000, 100),
            rec_at("c", 6_000, 100),
        ];
        let ids = |(b, a): (Option<&Recording>, Option<&Recording>)| {
            (b.map(|r| r.id.clone()), a.map(|r| r.id.clone()))
        };
        let pair = |b: Option<&str>, a: Option<&str>| (b.map(String::from), a.map(String::from));
        assert_eq!(
            ids(nearby_recordings(&recs, 4_000)),
            pair(Some("b"), Some("c"))
        );
        // A recording starting exactly then counts as before (it may cover it).
        assert_eq!(
            ids(nearby_recordings(&recs, 6_000)),
            pair(Some("c"), Some("late"))
        );
        assert_eq!(ids(nearby_recordings(&recs, 500)), pair(None, Some("a")));
        assert_eq!(
            ids(nearby_recordings(&recs, 10_000)),
            pair(Some("late"), None)
        );
        assert_eq!(ids(nearby_recordings(&[], 10_000)), pair(None, None));
    }

    #[test]
    fn trial_time_is_saved_or_bounded_by_launch_and_other_trials() {
        let launch = 1_795_919_037_198;
        let t = |id, started_at_ms, recording: Option<&str>| Trial {
            id,
            started_at_ms,
            recording: recording.map(Into::into),
            ..trial(Vec::new())
        };
        // Starts at raw gameTime 100, which the recording shows at 99.3 s.
        let recs = [rec_at("r", launch + 600_000, 400_000)];
        let trials = [
            t(launch, None, None),
            t(launch + 1, Some(launch + 300_000), None),
            t(launch + 2, None, None),
            t(launch + 3, None, Some("r")),
            t(launch + 4, None, None),
        ];
        let time = |i: usize| trial_time(&trials, &trials[i], &recs).unwrap();
        // No saved start: after the launch, before the next known start.
        assert_eq!(
            time(0),
            TrialTime {
                from_ms: launch,
                to_ms: Some(launch + 300_000),
                estimated: true,
                length_s: Some(100.0),
            }
        );
        assert_eq!(
            (time(1).from_ms, time(1).to_ms, time(1).estimated),
            (launch + 300_000, Some(launch + 300_000), false)
        );
        // Between a saved start and one read off a linked recording.
        assert_eq!(
            (time(2).from_ms, time(2).to_ms, time(2).estimated),
            (launch + 300_000, Some(launch + 699_300), true)
        );
        assert_eq!(
            (time(3).from_ms, time(3).estimated),
            (launch + 699_300, false)
        );
        // Nothing after it is known.
        assert_eq!((time(4).from_ms, time(4).to_ms), (launch + 699_300, None));
        // A test-sized id is not a time, and nothing else bounds it.
        let lone = [t(7, None, None)];
        assert_eq!(trial_time(&lone, &lone[0], &[]), None);
    }

    fn temp_root(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("jungle-clear-review-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A finished own recording `id` started `minute` minutes past 04:00.
    fn write_own(root: &Path, id: &str, minute: u32) {
        let dir = root.join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("recording.json"),
            format!(
                r#"{{"id":"{id}","startedAt":"2026-11-30T04:{minute:02}:00.000Z","status":"ready","source":"jungle-clear"}}"#
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("timeline.json"),
            r#"[{"videoMs":0,"gameTime":1,"gold":500,"level":1},{"videoMs":1000,"gameTime":2,"gold":500,"level":1}]"#,
        )
        .unwrap();
        std::fs::write(dir.join("video.mp4"), b"").unwrap();
    }

    fn ids(recordings: &[Recording]) -> Vec<&str> {
        recordings.iter().map(|r| r.id.as_str()).collect()
    }

    #[test]
    fn a_trial_finds_its_recording_by_id_after_the_list_was_read() {
        let root = temp_root("by-id");
        write_own(&root, "a", 10);
        let mut list = recording::scan(&root);
        // Recorded after the list was read (the app was already running).
        write_own(&root, "b", 5);
        load_wanted(&mut list, &root, ["b", "a", "missing"]);
        // Sorted by start; nothing doubled; a missing id adds nothing.
        assert_eq!(ids(&list), ["b", "a"]);
        load_wanted(&mut list, &root, ["b"]);
        assert_eq!(list.len(), 2);
        // An id that is not a plain folder name is never followed.
        write_own(&root.join("nested"), "c", 20);
        load_wanted(&mut list, &root, ["nested/c", "../c", ""]);
        assert_eq!(ids(&list), ["b", "a"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recordings_are_read_again_when_the_recorder_starts_or_finishes_one() {
        let root = temp_root("refresh");
        write_own(&root, "a", 10);
        let changes = Arc::new(AtomicU64::new(3));
        let mut state = ReviewState::new(Arc::clone(&changes));
        assert_eq!(ids(state.refresh(Some(&root), [])), ["a"]);
        // A new recording no trial names yet stays unseen until the
        // recorder says something changed.
        write_own(&root, "b", 20);
        assert_eq!(ids(state.refresh(Some(&root), [])), ["a"]);
        changes.fetch_add(1, Ordering::AcqRel);
        assert_eq!(ids(state.refresh(Some(&root), [])), ["a", "b"]);
        // A deleted recording drops out on the next change.
        std::fs::remove_dir_all(root.join("a")).unwrap();
        changes.fetch_add(1, Ordering::AcqRel);
        assert_eq!(ids(state.refresh(Some(&root), [])), ["b"]);
        assert!(state.refresh(None, ["b"]).len() == 1);
        std::fs::remove_dir_all(root).unwrap();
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
        assert_eq!(plain[0].split.start_source, Some(StartSource::Hit));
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
                camp: None,
            },
            Mark {
                kind: MarkKind::LeaveStart,
                game_time: 179.0,
                camp: None,
            },
            Mark {
                kind: MarkKind::AttackStart,
                game_time: 185.0,
                camp: None,
            },
        ]);
        let rows = review_rows(&camps, &marked, None, Some(&recording()));
        assert!(close(rows[0].split.hit, 56.0));
        assert_eq!(rows[0].split.start_source, Some(StartSource::Mark));
        assert!(close(rows[0].detected_hit, 57.0));
        assert!(close(rows[0].split.travel, 1.0));
        assert!(close(rows[0].split.fight, 24.0));
        assert!(close(rows[0].split.leave, 79.0));
        assert!(close(rows[0].split.overlap, 1.0));
        assert!(close(rows[1].split.actual_travel, 6.0));
        // Travel is watched from 2 s before the previous kill, the fight 1 s
        // before it starts; the first camp's travel from its spawn.
        assert!(close(rows[1].travel_seek, 177.3));
        assert!(close(rows[1].fight_seek, 183.3));
        assert!(close(rows[0].travel_seek, 152.3));
        assert!(close(rows[1].split.travel, 5.0));
        assert!(close(rows[1].split.fight, 15.0));
        assert!(close(rows[1].seek, 183.3));
        // The own times in the table: the kill 5 s before, the fight start
        // 1 s before (the mark when there is one), the leave start 2 s before.
        assert!(close(rows[0].kill_seek, 174.3));
        assert!(close(rows[0].fight_seek, 154.3));
        assert!(close(rows[0].leave_seek, 176.3));
        assert_eq!(rows[1].leave_seek, None);
        assert_eq!(rows[2].kill_seek, None);
        assert_eq!(review_rows(&camps, &marked, None, None)[0].kill_seek, None);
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
            fight_start_sources: vec![],
            video_url: None,
            video_anchor: None,
            video_offset: None,
            champion: None,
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
