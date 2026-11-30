mod compare;
mod live;
mod model;
mod recording;
mod review;
mod stats;
mod store;
mod tracker;

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

use compare::{Breakdown, Loss, SplitRow, biggest_loss, breakdown, trial_rows};
use model::{
    Camp, Reference, Route, Trial, manual_sources, parse_champion, parse_reference_times,
    parse_reference_video, youtube_url_at, youtube_video_id,
};
use stats::{Stats, StatsFilter, local_day_start, route_stats};
use store::Store;
use tracker::Tracker;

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
    /// Minutes the window's clock is ahead of UTC, for where "today" begins.
    utc_offset_min: i32,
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

/// Everything the window shows. Every command returns it and the poll loop emits it.
#[derive(Serialize, PartialEq)]
struct Snapshot {
    connected: bool,
    game_time: Option<f64>,
    /// In-game clock: seconds since the running trial began (a reset restarts it).
    trial_time: Option<f64>,
    routes: Vec<Route>,
    route: Route,
    references: Vec<Reference>,
    reference_id: Option<String>,
    current: Option<TrialView>,
    history: Vec<TrialView>,
    stats_filter: StatsFilter,
    /// The route's stats under `stats_filter`, against the selected reference.
    stats: Stats,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl App {
    fn new(path: PathBuf) -> Self {
        let store = Store::load(&path);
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
            utc_offset_min: 0,
        }
    }

    /// Persists a trial the tracker closed plus the running one.
    fn record(&mut self, closed: Option<Trial>) {
        let running = self
            .tracker
            .current()
            .filter(|t| !t.kills.is_empty())
            .cloned();
        let changed = closed
            .into_iter()
            .chain(running)
            .fold(false, |acc, t| self.store.upsert_trial(t) | acc);
        if changed {
            self.save();
        }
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

    fn reroute_trial(&mut self, trial_id: u64, route_id: &str) -> Result<(), String> {
        self.not_running(trial_id)?;
        self.store.reroute_trial(trial_id, route_id)?;
        self.save();
        Ok(())
    }

    fn snapshot(&self) -> Snapshot {
        let route = self.store.active_route();
        let current = self.tracker.current();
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
            game_time: self.game_time,
            trial_time: self.game_time.zip(current).map(|(g, t)| g - t.started_at),
            routes: self.store.all_routes(),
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
            route,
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

#[tauri::command]
fn manual_split(app: Shared) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        a.tracker.manual_split();
        a.record(None);
        Ok(())
    })
}

#[tauri::command]
fn undo_split(app: Shared) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        a.tracker.undo();
        a.record(None);
        Ok(())
    })
}

async fn poll(handle: AppHandle) {
    let client = live::client();
    let mut failures = 0u32;
    let mut last_emitted = None;
    loop {
        let result = live::fetch(&client).await;
        let snapshot = {
            let state = handle.state::<Mutex<App>>();
            let Ok(mut app) = state.lock() else { return };
            match result {
                Ok((sample, champion)) => {
                    failures = 0;
                    app.connected = true;
                    app.game_time = Some(sample.game_time);
                    let closed = app.tracker.feed(sample);
                    app.tracker.stamp_start(now_ms());
                    app.tracker.stamp_champion(champion.as_deref());
                    app.record(closed);
                }
                Err(_) => {
                    failures += 1;
                    if failures == DISCONNECT_AFTER {
                        app.connected = false;
                        app.game_time = None;
                        let closed = app.tracker.disconnect();
                        app.record(closed);
                    }
                }
            }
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
            let path = app.path().app_data_dir()?.join("store.json");
            app.manage(Mutex::new(App::new(path)));
            app.manage(Mutex::new(review::ReviewState::default()));
            tauri::async_runtime::spawn(poll(app.handle().clone()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            set_stats_filter,
            select_route,
            save_route,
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
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::TrialStatus;
    use tracker::Sample;

    #[test]
    fn the_running_trial_can_be_neither_deleted_nor_moved() {
        let dir = std::env::temp_dir().join(format!("jungle-clear-app-{}", std::process::id()));
        let mut app = App::new(dir.join("store.json"));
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
            status: TrialStatus::Aborted,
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
        std::fs::remove_dir_all(dir).unwrap();
    }
}
