use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::{Reference, Route, Trial, TrialStatus, builtin_routes};
use crate::tracker::DetectConfig;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub detect: DetectConfig,
}

/// Everything the app keeps between runs, stored as one JSON file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    /// User-made routes. Built-in presets are not stored.
    pub routes: Vec<Route>,
    pub references: Vec<Reference>,
    pub trials: Vec<Trial>,
    pub selected_route: Option<String>,
    pub selected_reference: Option<String>,
    pub settings: Settings,
}

impl Store {
    /// Reads the store. A missing file is an empty store. An unreadable file is
    /// moved aside to `<name>.broken` so it is never overwritten.
    pub fn load(path: &Path) -> Store {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(_) => return Store::default(),
        };
        match serde_json::from_str::<Store>(&text) {
            Ok(mut store) => {
                // A trial still running when the app quit can never finish.
                for trial in &mut store.trials {
                    if trial.status == TrialStatus::InProgress {
                        trial.status = TrialStatus::Aborted;
                    }
                }
                store
            }
            Err(err) => {
                eprintln!(
                    "store at {} is unreadable ({err}); starting empty",
                    path.display()
                );
                let _ = fs::rename(path, path.with_extension("json.broken"));
                Store::default()
            }
        }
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

    pub fn all_routes(&self) -> Vec<Route> {
        let mut routes = builtin_routes();
        routes.extend(self.routes.iter().cloned());
        routes
    }

    pub fn route(&self, id: &str) -> Option<Route> {
        self.all_routes().into_iter().find(|r| r.id == id)
    }

    /// The selected route, falling back to the first preset.
    pub fn active_route(&self) -> Route {
        self.selected_route
            .as_deref()
            .and_then(|id| self.route(id))
            .unwrap_or_else(|| builtin_routes().remove(0))
    }

    /// The selected reference if it belongs to `route_id`.
    pub fn active_reference(&self, route_id: &str) -> Option<&Reference> {
        let id = self.selected_reference.as_deref()?;
        self.references
            .iter()
            .find(|r| r.id == id && r.route_id == route_id)
    }

    /// Inserts or replaces a trial by id. Returns whether anything changed.
    pub fn upsert_trial(&mut self, trial: Trial) -> bool {
        match self.trials.iter_mut().find(|t| t.id == trial.id) {
            Some(existing) if *existing == trial => false,
            Some(existing) => {
                *existing = trial;
                true
            }
            None => {
                self.trials.push(trial);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Mark, MarkKind};

    fn trial(id: u64, status: TrialStatus) -> Trial {
        Trial {
            id,
            route_id: "red-6".into(),
            started_at: 0.0,
            kills: vec![100.0],
            hits: vec![Some(90.0)],
            status,
            marks: vec![Mark {
                kind: MarkKind::AttackStart,
                game_time: 89.0,
            }],
            recording: Some("rec".into()),
        }
    }

    #[test]
    fn round_trips_and_aborts_unfinished_trials() {
        let dir = std::env::temp_dir().join(format!("jungle-clear-test-{}", std::process::id()));
        let path = dir.join("store.json");
        let mut store = Store::default();
        store.upsert_trial(trial(1, TrialStatus::InProgress));
        store.upsert_trial(trial(2, TrialStatus::Completed));
        store.save(&path).unwrap();

        let loaded = Store::load(&path);
        assert_eq!(loaded.trials[0].status, TrialStatus::Aborted);
        assert_eq!(loaded.trials[0].marks, store.trials[0].marks);
        assert_eq!(loaded.trials[0].recording, store.trials[0].recording);
        assert_eq!(loaded.trials[1].status, TrialStatus::Completed);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn loads_a_store_saved_before_reference_fight_starts() {
        let dir = std::env::temp_dir().join(format!("jungle-clear-old-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("store.json");
        fs::write(
            &path,
            r#"{"references":[{"id":"ref-1","route_id":"red-6","name":"お手本","kills":[80.0,95.5]}],
                "selected_reference":"ref-1"}"#,
        )
        .unwrap();
        let store = Store::load(&path);
        let reference = store.active_reference("red-6").unwrap();
        assert_eq!(reference.kills, [80.0, 95.5]);
        assert!(reference.fight_starts.is_empty());
        assert!(path.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unreadable_file_is_moved_aside() {
        let dir = std::env::temp_dir().join(format!("jungle-clear-broken-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("store.json");
        fs::write(&path, "{not json").unwrap();
        assert_eq!(Store::load(&path), Store::default());
        assert!(!path.exists());
        assert!(dir.join("store.json.broken").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn upsert_reports_changes() {
        let mut store = Store::default();
        assert!(store.upsert_trial(trial(1, TrialStatus::InProgress)));
        assert!(!store.upsert_trial(trial(1, TrialStatus::InProgress)));
        assert!(store.upsert_trial(trial(1, TrialStatus::Completed)));
        assert_eq!(store.trials.len(), 1);
    }

    #[test]
    fn active_route_falls_back_to_first_preset() {
        let store = Store {
            selected_route: Some("gone".into()),
            ..Store::default()
        };
        assert_eq!(store.active_route().id, "red-6");
    }
}
