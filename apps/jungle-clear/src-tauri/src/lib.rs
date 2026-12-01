mod capture;
mod compare;
mod live;
mod migrate;
mod model;
mod recording;
mod review;
mod stats;
mod store;
mod tracker;
mod trend;

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State};
use tauri_plugin_opener::OpenerExt;

use capture::{RecordStatus, Recorder, TimelineSample};
use compare::{Breakdown, Loss, SplitRow, biggest_loss, breakdown, trial_rows};
use model::{
    Camp, Reference, Route, Trial, manual_sources, parse_champion, parse_reference_times,
    parse_reference_video, youtube_url_at, youtube_video_id,
};
use stats::{Stats, StatsFilter, local_day_start, route_stats};
use store::{RouteUse, Store};
use tracker::Tracker;
use trend::{Trend, TrendFilter, route_trend};

const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// Consecutive failed polls (2 s) before the game counts as gone.
const DISCONNECT_AFTER: u32 = 8;
const HISTORY_LEN: usize = 20;

struct App {
    store: Store,
    path: PathBuf,
    tracker: Tracker,
    connected: bool,
    game_time: Option<f64>,
    /// The mode of a connected game that is not the practice tool, which
    /// the app does not record.
    other_mode: Option<String>,
    /// Consecutive failed polls.
    failures: u32,
    /// Minutes the window's clock is ahead of UTC, for where "today" begins.
    utc_offset_min: i32,
    recorder: Recorder,
    /// The running trial began before trials were turned on, so it is
    /// neither saved nor recorded: recording starts with the next reset.
    skip: Option<u64>,
}

#[derive(Serialize, PartialEq)]
struct TrialView {
    #[serde(flatten)]
    trial: Trial,
    rows: Vec<SplitRow>,
    /// Kills left out of `rows`: one recorded before its camp spawned (see
    /// `Trial::spawned_kills`) and every kill after it.
    ignored_kills: usize,
    /// Where the most time was lost to the reference, if anywhere.
    loss: Option<Loss>,
    /// The overall delta split into travel and fight.
    breakdown: Option<Breakdown>,
    /// Ids of the other routes the trial can be moved to (`Store::routes_for`).
    movable_to: Vec<String>,
}

/// A reference the trend can compare with.
#[derive(Serialize, PartialEq)]
struct ReferenceChoice {
    id: String,
    name: String,
    champion: Option<String>,
}

/// The trend of one route (`TrendFilter::route`, else the selected route).
#[derive(Serialize, PartialEq)]
struct TrendView {
    route_id: String,
    /// The references on the route.
    references: Vec<ReferenceChoice>,
    /// The one compared with (see `TrendFilter::reference`).
    reference_id: Option<String>,
    #[serde(flatten)]
    trend: Trend,
}

/// Everything the window shows. Every command returns it and the poll loop emits it.
#[derive(Serialize, PartialEq)]
struct Snapshot {
    connected: bool,
    /// Set while the connected game is not the practice tool: nothing is
    /// recorded. "" when the game gave no mode.
    other_mode: Option<String>,
    game_time: Option<f64>,
    /// In-game clock: seconds since the running trial began (a reset restarts it).
    trial_time: Option<f64>,
    routes: Vec<Route>,
    /// What uses each user-made route, in `Store::routes` order.
    route_uses: Vec<RouteUse>,
    route: Route,
    references: Vec<Reference>,
    reference_id: Option<String>,
    current: Option<TrialView>,
    history: Vec<TrialView>,
    stats_filter: StatsFilter,
    /// The route's stats under `stats_filter`, against the selected reference.
    stats: Stats,
    trend_filter: TrendFilter,
    /// The trend under `trend_filter`.
    trend: TrendView,
    /// Whether practice-tool games make trials (`Settings::record_trials`).
    record_trials: bool,
    /// Trials were turned on during a trial, which is not recorded: the
    /// next reset starts the first one that is.
    awaiting_reset: bool,
    recording: RecordStatus,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl App {
    /// `recordings`: where recordings go (`None` without a video folder).
    fn new(path: PathBuf, recordings: Option<PathBuf>) -> Self {
        let mut store = Store::load(&path);
        // The trend opens on what was played last, not where it was left.
        let latest = trend::latest_trial(&store.trials).cloned();
        store.settings.trend.open_at(latest.as_ref());
        let route = store.active_route();
        let tracker = Tracker::new(
            store.settings.detect,
            route.id.clone(),
            route.spawns(),
            now_ms(),
        );
        Self {
            store,
            path,
            tracker,
            connected: false,
            game_time: None,
            other_mode: None,
            failures: 0,
            utc_offset_min: 0,
            recorder: Recorder::new(recordings),
            skip: None,
        }
    }

    /// Whether trial `id` is saved: trials are on and it is not `skip`.
    fn recorded(&self, id: u64) -> bool {
        self.store.settings.record_trials && self.skip != Some(id)
    }

    /// The running trial, if it is being recorded. The tracker runs even
    /// while trials are off, to see the reset that starts the next one.
    fn tracked(&self) -> Option<&Trial> {
        self.tracker.current().filter(|t| self.recorded(t.id))
    }

    /// Takes one poll's result, read at tick `read_at` (see `capture`). Only
    /// a practice tool game reaches the tracker and the recorder; any other
    /// mode closes the running trial, finishes the recording and records
    /// nothing. The screen is recorded only while a trial is (`tracked`).
    fn observe(&mut self, result: Result<live::Reading, String>, now_ms: u64, read_at: i64) {
        match result {
            Ok(live::Reading::Practice { sample, champion }) => {
                self.failures = 0;
                self.connected = true;
                self.other_mode = None;
                self.game_time = Some(sample.game_time);
                let timeline = TimelineSample {
                    tick: read_at,
                    game_time: sample.game_time,
                    gold: sample.gold,
                    level: sample.level,
                };
                let closed = self.tracker.feed(sample);
                let recording = if self.tracked().is_some() {
                    let settings = self.store.settings.recording.clone();
                    self.recorder.sample(&settings, timeline, now_ms)
                } else {
                    self.recorder.stop();
                    None
                };
                self.tracker.stamp_start(now_ms);
                self.tracker.stamp_champion(champion.as_deref());
                self.tracker.stamp_recording(recording.as_deref());
                self.record(closed);
            }
            Ok(live::Reading::OtherMode(mode)) => {
                self.failures = 0;
                self.connected = true;
                self.other_mode = Some(mode);
                self.game_time = None;
                let closed = self.tracker.disconnect();
                self.record(closed);
                self.recorder.stop();
            }
            Err(_) => {
                self.failures += 1;
                if self.failures == DISCONNECT_AFTER {
                    self.connected = false;
                    self.other_mode = None;
                    self.game_time = None;
                    let closed = self.tracker.disconnect();
                    self.record(closed);
                    self.recorder.stop();
                }
            }
        }
    }

    /// Persists a trial the tracker closed plus the running one, if they are
    /// recorded.
    fn record(&mut self, closed: Option<Trial>) {
        let closed = closed.filter(|t| self.recorded(t.id));
        let running = self.tracked().filter(|t| !t.kills.is_empty()).cloned();
        // Once the skipped trial is over, it is not needed any more.
        if self.tracker.current().map(|t| t.id) != self.skip {
            self.skip = None;
        }
        let changed = closed
            .into_iter()
            .chain(running)
            .fold(false, |acc, t| self.store.upsert_trial(t) | acc);
        if changed {
            self.save();
        }
    }

    /// Turns trials on or off and keeps it for the next run. Off, the running
    /// trial ends there as aborted and the recording finishes; on, recording
    /// waits for the next reset, since the running trial began without it.
    fn set_record_trials(&mut self, enabled: bool) {
        if enabled == self.store.settings.record_trials {
            return;
        }
        if enabled {
            self.skip = self.tracker.current().map(|t| t.id);
        } else {
            let closed = self.tracker.disconnect();
            self.record(closed);
            self.recorder.stop();
        }
        self.store.settings.record_trials = enabled;
        self.save();
    }

    fn save(&self) {
        if let Err(err) = self.store.save(&self.path) {
            eprintln!("failed to save {}: {err}", self.path.display());
        }
    }

    fn view(&self, trial: &Trial) -> TrialView {
        let camps = self
            .store
            .route(&trial.route_id)
            .map(|r| r.camps)
            .unwrap_or_default();
        let rows = trial_rows(&camps, trial, self.store.active_reference(&trial.route_id));
        TrialView {
            // Without its route there is nothing to check against.
            ignored_kills: match camps.is_empty() {
                true => 0,
                false => trial.kills.len() - trial.spawned_kills(&camps),
            },
            trial: trial.clone(),
            loss: biggest_loss(&rows),
            breakdown: breakdown(&rows),
            rows,
            movable_to: self.store.routes_for(trial),
        }
    }

    /// The running trial belongs to the tracker, which saves it again on
    /// every poll: deleting or moving it would not stick.
    fn not_running(&self, trial_id: u64) -> Result<(), String> {
        if self.tracker.current().is_some_and(|t| t.id == trial_id) {
            return Err(
                "現在の試行は、リセットで区切られてから消したり付け替えたりできます".into(),
            );
        }
        Ok(())
    }

    fn delete_trial(&mut self, trial_id: u64) -> Result<(), String> {
        self.not_running(trial_id)?;
        self.store.delete_trial(trial_id)?;
        self.save();
        Ok(())
    }

    /// Leaves a finished trial out of the stats and the trend, or counts it
    /// again. The running trial is saved again on every poll from the
    /// tracker's copy, so the flag would not stick.
    fn set_excluded(&mut self, trial_id: u64, excluded: bool) -> Result<(), String> {
        if self.tracker.current().is_some_and(|t| t.id == trial_id) {
            return Err("現在の試行は、リセットで区切られてから集計から外せます".into());
        }
        self.store.set_excluded(trial_id, excluded)?;
        self.save();
        Ok(())
    }

    fn trend(&self) -> TrendView {
        let filter = &self.store.settings.trend;
        let route = filter
            .route
            .as_deref()
            .and_then(|id| self.store.route(id))
            .unwrap_or_else(|| self.store.active_route());
        let on_route: Vec<&Reference> = self
            .store
            .references
            .iter()
            .filter(|r| r.route_id == route.id)
            .collect();
        let reference = filter
            .reference
            .as_deref()
            .and_then(|id| on_route.iter().find(|r| r.id == id).copied())
            .or_else(|| self.store.active_reference(&route.id))
            .or_else(|| on_route.first().copied());
        TrendView {
            trend: route_trend(
                &route.id,
                &route.camps,
                &self.store.trials,
                reference,
                filter,
            ),
            route_id: route.id,
            references: on_route
                .iter()
                .map(|r| ReferenceChoice {
                    id: r.id.clone(),
                    name: r.name.clone(),
                    champion: r.champion.clone(),
                })
                .collect(),
            reference_id: reference.map(|r| r.id.clone()),
        }
    }

    fn reroute_trial(&mut self, trial_id: u64, route_id: &str) -> Result<(), String> {
        self.not_running(trial_id)?;
        self.store.reroute_trial(trial_id, route_id)?;
        self.save();
        Ok(())
    }

    /// The route the tracker is timing a trial on, if one is running.
    fn running_route(&self) -> Option<&str> {
        self.tracker.current().map(|t| t.route_id.as_str())
    }

    /// Camps of a route the running trial is on cannot change: its kills
    /// are counted against them.
    fn reorder_route(&mut self, route_id: &str, camps: Vec<Camp>) -> Result<(), String> {
        if self.running_route() == Some(route_id) {
            return Err(
                "いま走っている試行のルートは、別のルートを選んでから順番を直してください".into(),
            );
        }
        self.store.reorder_route(route_id, camps)?;
        if self.store.selected_route.as_deref() == Some(route_id) {
            // No trial runs on it, so this closes nothing.
            let route = self.store.active_route();
            self.select_route(route);
        }
        self.save();
        Ok(())
    }

    /// The selected route and the running trial's route stay.
    fn delete_route(&mut self, route_id: &str, with_trials: bool) -> Result<(), String> {
        if self.store.active_route().id == route_id || self.running_route() == Some(route_id) {
            return Err(
                "いま選んでいるルートは消せません。別のルートを選んでから消してください".into(),
            );
        }
        self.store.delete_route(route_id, with_trials)?;
        self.save();
        Ok(())
    }

    fn snapshot(&self) -> Snapshot {
        let route = self.store.active_route();
        let current = self.tracked();
        let history = self
            .store
            .trials
            .iter()
            .rev()
            .filter(|t| t.route_id == route.id && Some(t.id) != current.map(|c| c.id))
            .take(HISTORY_LEN)
            .map(|t| self.view(t))
            .collect();
        let reference = self.store.active_reference(&route.id);
        let stats = route_stats(
            &route.id,
            &route.camps,
            &self.store.trials,
            reference,
            &self.store.settings.stats,
            local_day_start(now_ms(), self.utc_offset_min),
        );
        Snapshot {
            connected: self.connected,
            other_mode: self.other_mode.clone(),
            game_time: self.game_time,
            trial_time: self.game_time.zip(current).map(|(g, t)| g - t.started_at),
            routes: self.store.all_routes(),
            route_uses: self
                .store
                .routes
                .iter()
                .map(|r| self.store.route_use(&r.id))
                .collect(),
            references: self
                .store
                .references
                .iter()
                .filter(|r| r.route_id == route.id)
                .cloned()
                .collect(),
            reference_id: reference.map(|r| r.id.clone()),
            current: current.map(|t| self.view(t)),
            history,
            stats_filter: self.store.settings.stats.clone(),
            stats,
            trend_filter: self.store.settings.trend.clone(),
            trend: self.trend(),
            route,
            record_trials: self.store.settings.record_trials,
            awaiting_reset: self.store.settings.record_trials
                && self.skip.is_some()
                && self.tracker.current().map(|t| t.id) == self.skip,
            recording: self.recorder.status(&self.store.settings.recording),
        }
    }

    fn add_reference(&mut self, reference: Reference) {
        self.store.selected_reference = Some(reference.id.clone());
        self.store.references.push(reference);
        self.save();
    }

    fn select_route(&mut self, route: Route) {
        let closed = self.tracker.set_route(route.id.clone(), route.spawns());
        self.store.selected_route = Some(route.id);
        self.record(closed);
        self.save();
    }
}

type Shared<'a> = State<'a, Mutex<App>>;

fn with_app<T>(
    app: &Shared,
    f: impl FnOnce(&mut App) -> Result<T, String>,
) -> Result<Snapshot, String> {
    let mut app = app.lock().map_err(|e| e.to_string())?;
    f(&mut app)?;
    Ok(app.snapshot())
}

/// `utc_offset_minutes`: how far the window's clock is ahead of UTC, for
/// the stats' "today".
#[tauri::command]
fn get_snapshot(app: Shared, utc_offset_minutes: Option<i32>) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        if let Some(offset) = utc_offset_minutes {
            a.utc_offset_min = offset;
        }
        Ok(())
    })
}

/// Sets what the stats count and keeps it for the next run.
#[tauri::command]
fn set_stats_filter(app: Shared, filter: StatsFilter) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        a.store.settings.stats = filter;
        a.save();
        Ok(())
    })
}

/// Sets what the trend shows and keeps it for the next run.
#[tauri::command]
fn set_trend_filter(app: Shared, filter: TrendFilter) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        if filter.n == 0 {
            return Err("比べる回数は 1 以上にしてください".into());
        }
        a.store.settings.trend = filter;
        a.save();
        Ok(())
    })
}

/// Leaves a finished trial out of the stats and the trend, or counts it
/// again (see `App::set_excluded`). It stays in the history.
#[tauri::command]
fn set_trial_excluded(app: Shared, trial_id: u64, excluded: bool) -> Result<Snapshot, String> {
    with_app(&app, |a| a.set_excluded(trial_id, excluded))
}

/// Turns trials on or off (see `App::set_record_trials`).
#[tauri::command]
fn set_record_trials(app: Shared, enabled: bool) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        a.set_record_trials(enabled);
        Ok(())
    })
}

/// Turns recording on or off and keeps it for the next run. Turning it off
/// finishes the recording being made.
#[tauri::command]
fn set_recording(app: Shared, enabled: bool) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        a.store.settings.recording.enabled = enabled;
        if !enabled {
            a.recorder.stop();
        }
        a.save();
        Ok(())
    })
}

#[tauri::command]
fn select_route(app: Shared, route_id: String) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        let route = a.store.route(&route_id).ok_or("ルートが見つかりません")?;
        a.select_route(route);
        Ok(())
    })
}

#[tauri::command]
fn save_route(app: Shared, name: String, camps: Vec<Camp>) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        let name = name.trim().to_string();
        if name.is_empty() || camps.is_empty() {
            return Err("ルート名とキャンプを 1 つ以上入れてください".into());
        }
        let route = Route {
            id: format!("custom-{}", now_ms()),
            name,
            camps,
            builtin: false,
        };
        a.store.routes.push(route.clone());
        a.select_route(route);
        Ok(())
    })
}

/// Renames a user-made route; always allowed.
#[tauri::command]
fn rename_route(app: Shared, route_id: String, name: String) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        a.store.rename_route(&route_id, &name)?;
        a.save();
        Ok(())
    })
}

/// Replaces a user-made route's camps while nothing uses it.
#[tauri::command]
fn reorder_route(app: Shared, route_id: String, camps: Vec<Camp>) -> Result<Snapshot, String> {
    with_app(&app, |a| a.reorder_route(&route_id, camps))
}

/// Deletes a user-made route, with its trials when `with_trials`. A route
/// with a reference stays. Recordings are never touched.
#[tauri::command]
fn delete_route(app: Shared, route_id: String, with_trials: bool) -> Result<Snapshot, String> {
    with_app(&app, |a| a.delete_route(&route_id, with_trials))
}

#[tauri::command]
fn select_reference(app: Shared, reference_id: Option<String>) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        a.store.selected_reference = reference_id;
        a.save();
        Ok(())
    })
}

fn reference_name(name: &str) -> String {
    match name.trim() {
        "" => "お手本".to_string(),
        n => n.to_string(),
    }
}

/// What the reference form sends: a kill and an optional fight start (blank
/// when unknown) per camp as typed ("1:42.3"), an optional champion, and an
/// optional YouTube video with the video time where the first camp's fight
/// starts (see `Reference::video_anchor`).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReferenceForm {
    name: String,
    champion: String,
    times: Vec<String>,
    starts: Vec<String>,
    video_url: String,
    video_anchor: String,
}

/// Saves a typed-in reference for the active route and selects it.
#[tauri::command]
fn save_reference(app: Shared, form: ReferenceForm) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        let route = a.store.active_route();
        if form.times.len() != route.camps.len() {
            return Err("キャンプの数だけ時刻を入れてください".into());
        }
        let (kills, fight_starts) = parse_reference_times(&form.times, &form.starts)?;
        let (video_url, video_anchor) = parse_reference_video(&form.video_url, &form.video_anchor)?;
        a.add_reference(Reference {
            id: format!("ref-{}", now_ms()),
            route_id: route.id,
            name: reference_name(&form.name),
            kills,
            fight_start_sources: manual_sources(&fight_starts),
            fight_starts,
            video_url,
            video_anchor,
            video_offset: None,
            champion: parse_champion(&form.champion),
        });
        Ok(())
    })
}

/// Turns a completed trial into a reference for its route and selects it.
#[tauri::command]
fn reference_from_trial(app: Shared, trial_id: u64, name: String) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        let trial = a
            .store
            .trials
            .iter()
            .find(|t| t.id == trial_id)
            .ok_or("試行が見つかりません")?;
        let camps = a.store.route(&trial.route_id).map(|r| r.camps);
        if camps.is_some_and(|c| trial.spawned_kills(&c) < trial.kills.len()) {
            return Err("キャンプが湧く前の撃破がある試行はお手本にできません".into());
        }
        let reference = trial
            .to_reference(format!("ref-{}", now_ms()), reference_name(&name))
            .ok_or("お手本にできるのは完走した試行だけです")?;
        a.add_reference(reference);
        Ok(())
    })
}

/// Overwrites a saved reference with the form and selects it; its id and
/// route stay.
#[tauri::command]
fn update_reference(app: Shared, id: String, form: ReferenceForm) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        a.store.update_reference(
            &id,
            reference_name(&form.name),
            &form.champion,
            &form.times,
            &form.starts,
            (&form.video_url, &form.video_anchor),
        )?;
        a.store.selected_reference = Some(id);
        a.save();
        Ok(())
    })
}

#[tauri::command]
fn delete_reference(app: Shared, reference_id: String) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        a.store.references.retain(|r| r.id != reference_id);
        if a.store.selected_reference.as_deref() == Some(&reference_id) {
            a.store.selected_reference = None;
        }
        a.save();
        Ok(())
    })
}

/// Opens a reference's video at video second `at` in the default browser.
/// Only a YouTube watch URL built from the stored video id is ever opened.
#[tauri::command]
fn open_reference_video(
    handle: AppHandle,
    app: Shared,
    reference_id: String,
    at: f64,
) -> Result<(), String> {
    let url = {
        let app = app.lock().map_err(|e| e.to_string())?;
        let reference = app
            .store
            .references
            .iter()
            .find(|r| r.id == reference_id)
            .ok_or("お手本が見つかりません")?;
        let id = youtube_video_id(
            reference
                .video_url
                .as_deref()
                .ok_or("お手本に動画がありません")?,
        )?;
        youtube_url_at(&id, at)
    };
    handle
        .opener()
        .open_url(url, None::<&str>)
        .map_err(|e| format!("ブラウザで開けませんでした: {e}"))
}

/// Deletes a finished trial from the history and the stats. Its recording
/// and any reference made from it stay.
#[tauri::command]
fn delete_trial(app: Shared, trial_id: u64) -> Result<Snapshot, String> {
    with_app(&app, |a| a.delete_trial(trial_id))
}

/// Files a finished trial under another route, keeping the order of its
/// kills: its camps are renamed in the new route's order.
#[tauri::command]
fn reroute_trial(app: Shared, trial_id: u64, route_id: String) -> Result<Snapshot, String> {
    with_app(&app, |a| a.reroute_trial(trial_id, &route_id))
}

/// A trial that is not recorded has no splits to change.
#[tauri::command]
fn manual_split(app: Shared) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        if a.tracked().is_some() {
            a.tracker.manual_split();
            a.record(None);
        }
        Ok(())
    })
}

#[tauri::command]
fn undo_split(app: Shared) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        if a.tracked().is_some() {
            a.tracker.undo();
            a.record(None);
        }
        Ok(())
    })
}

async fn poll(handle: AppHandle) {
    let client = live::client();
    let mut last_emitted = None;
    loop {
        let sent = capture::ticks_now();
        let result = live::fetch(&client).await;
        // The game read its clock somewhere during the request; the middle
        // is the best guess, which takes out half the round trip.
        let read_at = sent + (capture::ticks_now() - sent) / 2;
        let snapshot = {
            let state = handle.state::<Mutex<App>>();
            let Ok(mut app) = state.lock() else { return };
            app.observe(result, now_ms(), read_at);
            app.snapshot()
        };
        if last_emitted.as_ref() != Some(&snapshot) {
            let _ = handle.emit("snapshot", &snapshot);
            last_emitted = Some(snapshot);
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            // Data saved as Jungle Clear lives under the old identifier.
            if let Some(old) = data_dir.parent().map(|p| p.join(migrate::OLD_IDENTIFIER))
                && let Err(err) = migrate::copy_app_data(&old, &data_dir)
            {
                eprintln!("could not copy data from {} ({err})", old.display());
            }
            let path = data_dir.join("store.json");
            let recordings = review::recordings_dir(app.handle());
            let state = App::new(path, recordings);
            let changes = state.recorder.changes();
            app.manage(Mutex::new(state));
            app.manage(Mutex::new(review::ReviewState::new(changes)));
            tauri::async_runtime::spawn(poll(app.handle().clone()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            set_stats_filter,
            set_trend_filter,
            set_trial_excluded,
            set_record_trials,
            set_recording,
            select_route,
            save_route,
            rename_route,
            reorder_route,
            delete_route,
            select_reference,
            save_reference,
            reference_from_trial,
            update_reference,
            delete_reference,
            open_reference_video,
            delete_trial,
            reroute_trial,
            manual_split,
            undo_split,
            review::review_trials,
            review::review_open,
            review::review_recorded,
            review::review_set_mark,
            review::review_undo_mark,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|handle, event| {
            // Finish the video and its files before the process goes.
            if let RunEvent::Exit = event
                && let Ok(mut app) = handle.state::<Mutex<App>>().lock()
            {
                app.recorder.stop();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use live::Reading;
    use tracker::Sample;

    fn app(name: &str) -> App {
        let dir = std::env::temp_dir().join(format!("jungle-clear-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // A recordings folder of its own: nothing may be recorded into it
        // outside the practice tool (and on this OS, at all).
        App::new(dir.join("store.json"), Some(dir.join("recordings")))
    }

    /// A trial start, then one camp's gold well after every camp spawned,
    /// and quiet long enough for it to count as a kill.
    fn one_kill() -> Vec<Sample> {
        one_kill_from(0.0)
    }

    /// `one_kill` from game time `t0`. After an earlier `one_kill`, its
    /// first sample (the starting 500 gold) is a practice-tool reset.
    fn one_kill_from(t0: f64) -> Vec<Sample> {
        let passive = tracker::DetectConfig::default().passive_gold_per_sec;
        let at = |since: f64, extra: f64| Sample {
            game_time: t0 + since,
            gold: 500.0 + passive * since + extra,
            level: 1,
            creep_score: 0,
            health: None,
        };
        vec![
            at(0.0, 0.0),
            at(69.0, 0.0),
            at(70.0, 100.0),
            at(73.0, 100.0),
        ]
    }

    #[test]
    fn trials_off_save_nothing_and_stay_off() {
        let mut app = app("trials-off");
        app.set_record_trials(false);
        for s in one_kill() {
            app.observe(practice(s), 1, 0);
        }
        // Neither the buttons nor a reset make a trial.
        app.tracker.manual_split();
        app.record(None);
        for s in one_kill_from(80.0) {
            app.observe(practice(s), 1, 0);
        }
        assert!(app.store.trials.is_empty());
        let snapshot = app.snapshot();
        assert!(snapshot.connected);
        assert!(!snapshot.record_trials);
        assert!(!snapshot.awaiting_reset);
        assert!(snapshot.current.is_none());
        assert_eq!(snapshot.trial_time, None);
        assert_eq!(snapshot.recording.recording, None);
        assert!(!app.path.with_file_name("recordings").exists());
        // Kept for the next run, still with no trial.
        let saved = Store::load(&app.path);
        assert!(!saved.settings.record_trials);
        assert!(saved.trials.is_empty());
    }

    #[test]
    fn turning_trials_off_aborts_the_running_one() {
        let mut app = app("trials-off-mid");
        for s in one_kill() {
            app.observe(practice(s), 1, 0);
        }
        assert_eq!(app.store.trials[0].status, model::TrialStatus::InProgress);
        app.set_record_trials(false);
        assert_eq!(app.store.trials.len(), 1);
        assert_eq!(app.store.trials[0].status, model::TrialStatus::Aborted);
        assert_eq!(app.store.trials[0].kills.len(), 1);
        // The rest of the game is not recorded.
        for s in one_kill_from(80.0) {
            app.observe(practice(s), 1, 0);
        }
        assert_eq!(app.store.trials.len(), 1);
        assert_eq!(
            Store::load(&app.path).trials[0].status,
            model::TrialStatus::Aborted
        );
    }

    #[test]
    fn turning_trials_on_waits_for_the_next_reset() {
        let mut app = app("trials-on-mid");
        app.set_record_trials(false);
        let first = one_kill();
        app.observe(practice(first[0]), 1, 0);
        app.set_record_trials(true);
        for s in &first[1..] {
            app.observe(practice(*s), 1, 0);
        }
        // The trial that began while off is neither saved nor shown.
        assert!(app.store.trials.is_empty());
        let snapshot = app.snapshot();
        assert!(snapshot.record_trials);
        assert!(snapshot.awaiting_reset);
        assert!(snapshot.current.is_none());
        app.tracker.manual_split();
        app.record(None);
        assert!(app.store.trials.is_empty());
        // The reset starts the first recorded trial.
        for s in one_kill_from(80.0) {
            app.observe(practice(s), 1, 0);
        }
        assert_eq!(app.store.trials.len(), 1);
        assert_eq!(app.store.trials[0].started_at, 80.0);
        assert_eq!(app.store.trials[0].kills, [150.0]);
        let snapshot = app.snapshot();
        assert!(!snapshot.awaiting_reset);
        assert_eq!(
            snapshot.current.map(|c| c.trial.id),
            Some(app.store.trials[0].id)
        );
    }

    #[test]
    fn trials_turned_on_between_games_start_with_the_game() {
        let mut app = app("trials-on-idle");
        app.set_record_trials(false);
        app.set_record_trials(true);
        for s in one_kill() {
            app.observe(practice(s), 1, 0);
        }
        assert_eq!(app.store.trials.len(), 1);
        assert!(!app.snapshot().awaiting_reset);
    }

    fn practice(sample: Sample) -> Result<Reading, String> {
        Ok(Reading::Practice {
            sample,
            champion: Some("Talon".to_string()),
        })
    }

    #[test]
    fn practice_tool_records_a_kill() {
        let mut app = app("practice");
        for s in one_kill() {
            app.observe(practice(s), 1, 0);
        }
        assert_eq!(app.store.trials.len(), 1);
        assert_eq!(app.store.trials[0].kills.len(), 1);
        let snapshot = app.snapshot();
        assert!(snapshot.connected);
        assert_eq!(snapshot.other_mode, None);
    }

    #[test]
    fn other_modes_record_nothing() {
        let mut app = app("other-mode");
        for _ in one_kill() {
            app.observe(Ok(Reading::OtherMode("CLASSIC".to_string())), 1, 0);
        }
        assert!(app.store.trials.is_empty());
        assert!(app.tracker.current().is_none());
        let snapshot = app.snapshot();
        assert!(snapshot.connected);
        assert_eq!(snapshot.other_mode.as_deref(), Some("CLASSIC"));
        assert_eq!(snapshot.game_time, None);
        assert!(snapshot.current.is_none());
        // Nor is the screen recorded.
        assert_eq!(snapshot.recording.recording, None);
        assert!(!app.path.with_file_name("recordings").exists());
    }

    #[test]
    fn leaving_the_practice_tool_closes_the_trial() {
        let mut app = app("leave-practice");
        for s in one_kill() {
            app.observe(practice(s), 1, 0);
        }
        app.observe(Ok(Reading::OtherMode("CLASSIC".to_string())), 1, 0);
        assert!(app.tracker.current().is_none());
        assert_eq!(app.store.trials.len(), 1);
        // A manual split has no trial to go to.
        app.tracker.manual_split();
        assert!(app.tracker.current().is_none());
        // Back in the practice tool, recording resumes.
        app.observe(practice(one_kill()[0]), 1, 0);
        assert_eq!(app.snapshot().other_mode, None);
        assert!(app.tracker.current().is_some());
    }

    #[test]
    fn disconnect_clears_the_mode() {
        let mut app = app("disconnect-mode");
        app.observe(Ok(Reading::OtherMode("ARAM".to_string())), 1, 0);
        for _ in 0..DISCONNECT_AFTER {
            app.observe(Err("gone".to_string()), 1, 0);
        }
        let snapshot = app.snapshot();
        assert!(!snapshot.connected);
        assert_eq!(snapshot.other_mode, None);
    }

    #[test]
    fn the_selected_and_running_routes_stay() {
        use model::Camp::*;
        let mut app = app("route-edit");
        let mine = Route {
            id: "mine".into(),
            name: "mine".into(),
            camps: vec![Blue, Gromp],
            builtin: false,
        };
        app.store.routes.push(mine.clone());
        app.select_route(mine.clone());
        // A trial starts running on it.
        app.observe(practice(one_kill()[0]), 1, 0);
        assert!(app.reorder_route("mine", vec![Gromp, Blue]).is_err());
        assert!(app.delete_route("mine", true).is_err());
        assert_eq!(app.store.route("mine"), Some(mine.clone()));
        assert_eq!(app.snapshot().route_uses[0].route_id, "mine");

        // Selected but with no trial running, its camps can change.
        app.observe(Err("gone".into()), 1, 0);
        for _ in 0..DISCONNECT_AFTER {
            app.observe(Err("gone".into()), 1, 0);
        }
        app.reorder_route("mine", vec![Gromp, Blue]).unwrap();
        assert_eq!(app.snapshot().route.camps, [Gromp, Blue]);
        assert!(app.delete_route("mine", true).is_err());

        app.select_route(app.store.route("blue-6").unwrap());
        app.delete_route("mine", true).unwrap();
        assert!(app.snapshot().route_uses.is_empty());
        assert!(Store::load(&app.path).routes.is_empty());
    }

    #[test]
    fn the_trend_opens_on_the_trial_played_last() {
        let first = app("trend-open");
        let mut store = first.store.clone();
        let trial = |id: u64, route: &str, champion: &str, ms: u64| Trial {
            id,
            route_id: route.into(),
            started_at: 0.0,
            started_at_ms: Some(ms),
            kills: vec![60.0],
            hits: vec![None],
            status: model::TrialStatus::Aborted,
            marks: Vec::new(),
            recording: None,
            champion: Some(champion.into()),
            excluded: false,
        };
        // The red one was played last, though saved first.
        store.trials = vec![
            trial(2, "red-6", "Talon", 2_000),
            trial(1, "blue-6", "Kayn", 1_000),
        ];
        // Left on the blue route with Kayn and 5 trials last time.
        store.settings.trend = TrendFilter {
            route: Some("blue-6".into()),
            champion: stats::ChampionFilter::Is("Kayn".into()),
            n: 5,
            reference: None,
        };
        store.save(&first.path).unwrap();
        let app = App::new(first.path.clone(), None);
        let snapshot = app.snapshot();
        assert_eq!(snapshot.trend.route_id, "red-6");
        assert_eq!(
            snapshot.trend_filter.champion,
            stats::ChampionFilter::Is("Talon".into())
        );
        assert_eq!(snapshot.trend_filter.n, 5);
    }

    #[test]
    fn finished_trials_can_be_excluded_and_the_trend_follows_its_route() {
        let mut app = app("exclude");
        app.tracker.feed(Sample {
            game_time: 0.0,
            gold: 500.0,
            level: 1,
            creep_score: 0,
            health: None,
        });
        let running = app.tracker.current().unwrap().clone();
        let finished = Trial {
            id: running.id + 1,
            route_id: "red-6".into(),
            kills: vec![60.0, 80.0, 100.0, 120.0, 140.0, 160.0],
            hits: vec![None; 6],
            status: model::TrialStatus::Completed,
            ..running.clone()
        };
        app.store.trials = vec![running.clone(), finished.clone()];
        assert!(app.set_excluded(running.id, true).is_err());
        assert_eq!(app.snapshot().trend.trend.counted, 1);
        app.set_excluded(finished.id, true).unwrap();
        let snapshot = app.snapshot();
        assert_eq!(snapshot.trend.route_id, "red-6");
        assert_eq!(snapshot.trend.trend.trials.len(), 1);
        assert_eq!(snapshot.trend.trend.counted, 0);
        assert_eq!(snapshot.stats.excluded, 1);
        assert!(Store::load(&app.path).trials[1].excluded);
        // Another route's trend, by the filter.
        app.store.settings.trend.route = Some("blue-6".into());
        assert_eq!(app.snapshot().trend.route_id, "blue-6");
        assert!(app.snapshot().trend.trend.trials.is_empty());
    }

    #[test]
    fn the_running_trial_can_be_neither_deleted_nor_moved() {
        let mut app = app("delete-move");
        app.tracker.feed(Sample {
            game_time: 0.0,
            gold: 500.0,
            level: 1,
            creep_score: 0,
            health: None,
        });
        let running = app.tracker.current().unwrap().clone();
        let finished = Trial {
            id: running.id + 1,
            kills: vec![80.0],
            hits: vec![None],
            status: model::TrialStatus::Aborted,
            ..running.clone()
        };
        app.store.trials = vec![running.clone(), finished.clone()];
        assert!(app.delete_trial(running.id).is_err());
        assert!(app.reroute_trial(running.id, "blue-6").is_err());
        assert_eq!(app.store.trials, [running.clone(), finished.clone()]);

        app.reroute_trial(finished.id, "blue-6").unwrap();
        assert_eq!(app.store.trials[1].route_id, "blue-6");
        app.delete_trial(finished.id).unwrap();
        assert_eq!(app.store.trials, [running]);
        // Both changes were saved.
        assert_eq!(Store::load(&app.path).trials.len(), 1);
    }
}
