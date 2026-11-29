mod compare;
mod live;
mod model;
mod recording;
mod review;
mod store;
mod tracker;

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use compare::{SplitRow, Times, split_rows};
use model::{Camp, Reference, Route, Trial, parse_reference_times};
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
}

#[derive(Serialize, PartialEq)]
struct TrialView {
    #[serde(flatten)]
    trial: Trial,
    rows: Vec<SplitRow>,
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
        let tracker = Tracker::new(store.settings.detect, route.id, route.camps.len(), now_ms());
        Self {
            store,
            path,
            tracker,
            connected: false,
            game_time: None,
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
        let reference = self.store.active_reference(&trial.route_id).map(|r| Times {
            kills: &r.kills,
            hits: &r.fight_starts,
        });
        let kills: Vec<f64> = trial.kills.iter().map(|k| k - trial.started_at).collect();
        // Attack-start marks set on the recording take the place of hits.
        let hits: Vec<Option<f64>> = trial
            .fight_starts()
            .iter()
            .map(|h| h.map(|h| h - trial.started_at))
            .collect();
        let own = Times {
            kills: &kills,
            hits: &hits,
        };
        TrialView {
            trial: trial.clone(),
            rows: split_rows(&camps, own, reference),
        }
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
            reference_id: self.store.active_reference(&route.id).map(|r| r.id.clone()),
            current: current.map(|t| self.view(t)),
            history,
            route,
        }
    }

    fn add_reference(&mut self, reference: Reference) {
        self.store.selected_reference = Some(reference.id.clone());
        self.store.references.push(reference);
        self.save();
    }

    fn select_route(&mut self, route: Route) {
        let closed = self.tracker.set_route(route.id.clone(), route.camps.len());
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

#[tauri::command]
fn get_snapshot(app: Shared) -> Result<Snapshot, String> {
    with_app(&app, |_| Ok(()))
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

/// Saves typed-in reference times ("1:42.3") for the active route and selects
/// them: a kill and an optional fight start (blank when unknown) per camp.
#[tauri::command]
fn save_reference(
    app: Shared,
    name: String,
    times: Vec<String>,
    starts: Vec<String>,
) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        let route = a.store.active_route();
        if times.len() != route.camps.len() {
            return Err("キャンプの数だけ時刻を入れてください".into());
        }
        let (kills, fight_starts) = parse_reference_times(&times, &starts)?;
        a.add_reference(Reference {
            id: format!("ref-{}", now_ms()),
            route_id: route.id,
            name: reference_name(&name),
            kills,
            fight_starts,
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
        let reference = trial
            .to_reference(format!("ref-{}", now_ms()), reference_name(&name))
            .ok_or("お手本にできるのは完走した試行だけです")?;
        a.add_reference(reference);
        Ok(())
    })
}

/// Overwrites a saved reference's name and times and selects it; its id and
/// route stay.
#[tauri::command]
fn update_reference(
    app: Shared,
    id: String,
    name: String,
    times: Vec<String>,
    starts: Vec<String>,
) -> Result<Snapshot, String> {
    with_app(&app, |a| {
        a.store
            .update_reference(&id, reference_name(&name), &times, &starts)?;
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
                Ok(sample) => {
                    failures = 0;
                    app.connected = true;
                    app.game_time = Some(sample.game_time);
                    let closed = app.tracker.feed(sample);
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
        .setup(|app| {
            let path = app.path().app_data_dir()?.join("store.json");
            app.manage(Mutex::new(App::new(path)));
            app.manage(Mutex::new(review::ReviewState::default()));
            tauri::async_runtime::spawn(poll(app.handle().clone()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            select_route,
            save_route,
            select_reference,
            save_reference,
            reference_from_trial,
            update_reference,
            delete_reference,
            manual_split,
            undo_split,
            review::review_trials,
            review::review_open,
            review::review_set_mark,
            review::review_undo_mark,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
