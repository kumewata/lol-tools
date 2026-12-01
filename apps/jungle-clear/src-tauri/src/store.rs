use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::capture::RecordSettings;
use crate::model::{
    Camp, Reference, Route, Trial, TrialStatus, builtin_routes, manual_sources, parse_champion,
    parse_reference_times, parse_reference_video,
};
use crate::stats::StatsFilter;
use crate::tracker::DetectConfig;
use crate::trend::TrendFilter;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub detect: DetectConfig,
    /// What the stats count, as last chosen.
    pub stats: StatsFilter,
    /// What the trend shows, as last chosen.
    pub trend: TrendFilter,
    /// Whether practice-tool games make trials at all. Off, nothing is saved
    /// or recorded (for practice that is not a clear: combos, ganks).
    pub record_trials: bool,
    /// Whether and how the game is recorded, while trials are.
    pub recording: RecordSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            detect: DetectConfig::default(),
            stats: StatsFilter::default(),
            trend: TrendFilter::default(),
            record_trials: true,
            recording: RecordSettings::default(),
        }
    }
}

/// What uses a route (`Store::route_use`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RouteUse {
    pub route_id: String,
    pub trials: usize,
    /// Names of the references on the route.
    pub references: Vec<String>,
}

impl RouteUse {
    pub fn is_empty(&self) -> bool {
        self.trials == 0 && self.references.is_empty()
    }

    /// "試行 3 件、お手本「A」" for the messages.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if self.trials > 0 {
            parts.push(format!("試行 {} 件", self.trials));
        }
        if !self.references.is_empty() {
            let names: String = self.references.iter().map(|n| format!("「{n}」")).collect();
            parts.push(format!("お手本{names}"));
        }
        parts.join("、")
    }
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
                store.migrate_video_offsets();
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

    /// Turns the video offsets of references saved before `video_anchor` into
    /// anchors that show the same moments.
    fn migrate_video_offsets(&mut self) {
        for i in 0..self.references.len() {
            let Some(offset) = self.references[i].video_offset.take() else {
                continue;
            };
            let first_camp = self
                .route(&self.references[i].route_id)
                .and_then(|r| r.camps.first().copied());
            let reference = &mut self.references[i];
            if reference.video_anchor.is_none() {
                reference.video_anchor = Some(offset + reference.anchor_time(first_camp));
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

    /// Overwrites a reference's name, champion, times and video, keeping its
    /// id and route. They are checked as when saving a new one.
    pub fn update_reference(
        &mut self,
        id: &str,
        name: String,
        champion: &str,
        times: &[String],
        starts: &[String],
        video: (&str, &str),
    ) -> Result<(), String> {
        let index = self
            .references
            .iter()
            .position(|r| r.id == id)
            .ok_or("お手本が見つかりません")?;
        let camps = self
            .route(&self.references[index].route_id)
            .ok_or("お手本のルートが見つかりません")?
            .camps;
        if times.len() != camps.len() {
            return Err("キャンプの数だけ時刻を入れてください".into());
        }
        let (kills, fight_starts) = parse_reference_times(times, starts)?;
        let (video_url, video_anchor) = parse_reference_video(video.0, video.1)?;
        let reference = &mut self.references[index];
        // A fight start left as it was keeps its source; a changed one was typed in.
        let typed = manual_sources(&fight_starts);
        reference.fight_start_sources = (0..fight_starts.len())
            .map(|i| {
                let old = reference.fight_starts.get(i).copied().flatten();
                let same = old
                    .zip(fight_starts[i])
                    .is_some_and(|(a, b)| (a - b).abs() < 0.05);
                if same {
                    reference.fight_start_sources.get(i).copied().flatten()
                } else {
                    typed[i]
                }
            })
            .collect();
        reference.name = name;
        reference.champion = parse_champion(champion);
        reference.kills = kills;
        reference.fight_starts = fight_starts;
        reference.video_url = video_url;
        reference.video_anchor = video_anchor;
        Ok(())
    }

    /// Removes a trial. References made from it keep their own copy of its
    /// times, and its recording is never touched.
    pub fn delete_trial(&mut self, id: u64) -> Result<(), String> {
        let index = self
            .trials
            .iter()
            .position(|t| t.id == id)
            .ok_or("試行が見つかりません")?;
        self.trials.remove(index);
        Ok(())
    }

    /// Leaves a trial out of the stats and the trend, or counts it again.
    pub fn set_excluded(&mut self, id: u64, excluded: bool) -> Result<(), String> {
        let trial = self
            .trials
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or("試行が見つかりません")?;
        trial.excluded = excluded;
        Ok(())
    }

    /// Files a trial under another route (see `Trial::fits_route`).
    pub fn reroute_trial(&mut self, id: u64, route_id: &str) -> Result<(), String> {
        let camps = self
            .route(route_id)
            .ok_or("ルートが見つかりません")?
            .camps
            .len();
        let trial = self
            .trials
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or("試行が見つかりません")?;
        trial.fits_route(camps)?;
        trial.route_id = route_id.to_string();
        Ok(())
    }

    /// Ids of the routes other than its own that `trial` can be filed under.
    pub fn routes_for(&self, trial: &Trial) -> Vec<String> {
        self.all_routes()
            .into_iter()
            .filter(|r| r.id != trial.route_id && trial.fits_route(r.camps.len()).is_ok())
            .map(|r| r.id)
            .collect()
    }

    /// What uses route `id`: its trials and the references timed on it.
    pub fn route_use(&self, id: &str) -> RouteUse {
        RouteUse {
            route_id: id.to_string(),
            trials: self.trials.iter().filter(|t| t.route_id == id).count(),
            references: self
                .references
                .iter()
                .filter(|r| r.route_id == id)
                .map(|r| r.name.clone())
                .collect(),
        }
    }

    /// The index of a user-made route. Built-in presets cannot be changed.
    fn custom_route_index(&self, id: &str) -> Result<usize, String> {
        if builtin_routes().iter().any(|r| r.id == id) {
            return Err("組み込みのルートは変えられません".into());
        }
        self.routes
            .iter()
            .position(|r| r.id == id)
            .ok_or_else(|| "ルートが見つかりません".into())
    }

    /// Renames a user-made route. Trials and references keep it by id, so
    /// this is always allowed.
    pub fn rename_route(&mut self, id: &str, name: &str) -> Result<(), String> {
        let index = self.custom_route_index(id)?;
        let name = name.trim();
        if name.is_empty() {
            return Err("ルート名を入れてください".into());
        }
        self.routes[index].name = name.to_string();
        Ok(())
    }

    /// Replaces a user-made route's camps. Trials and references keep kills,
    /// hits and marks by camp index, so a route anything uses keeps its camps.
    pub fn reorder_route(&mut self, id: &str, camps: Vec<Camp>) -> Result<(), String> {
        let index = self.custom_route_index(id)?;
        if camps.is_empty() {
            return Err("キャンプを 1 つ以上入れてください".into());
        }
        let used = self.route_use(id);
        if !used.is_empty() {
            return Err(format!(
                "{}が使っているので、キャンプの順番を直せません。名前だけなら変えられます",
                used.describe()
            ));
        }
        self.routes[index].camps = camps;
        Ok(())
    }

    /// Deletes a user-made route. Its trials go with it only when
    /// `with_trials` is set; a reference on it always stops the delete, since
    /// references are typed in by hand. Recordings are never touched.
    pub fn delete_route(&mut self, id: &str, with_trials: bool) -> Result<(), String> {
        let index = self.custom_route_index(id)?;
        let used = self.route_use(id);
        if !used.references.is_empty() {
            return Err(format!(
                "{}が使っているので消せません。お手本を先に消すか、別のルートで作り直してください",
                RouteUse { trials: 0, ..used }.describe()
            ));
        }
        if used.trials > 0 && !with_trials {
            return Err(format!(
                "{}が使っているので消せません。試行を別のルートへ移すか、試行ごと消してください",
                used.describe()
            ));
        }
        self.trials.retain(|t| t.route_id != id);
        self.routes.remove(index);
        if self.selected_route.as_deref() == Some(id) {
            self.selected_route = None;
        }
        Ok(())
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
    use crate::model::{Camp, Mark, MarkKind, StartSource};

    fn trial(id: u64, status: TrialStatus) -> Trial {
        Trial {
            id,
            route_id: "red-6".into(),
            started_at: 0.0,
            started_at_ms: None,
            kills: vec![100.0],
            hits: vec![Some(90.0)],
            status,
            marks: vec![Mark {
                kind: MarkKind::AttackStart,
                game_time: 89.0,
                camp: Some(0),
            }],
            recording: Some("rec".into()),
            champion: None,
            excluded: false,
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
    fn loads_trials_saved_before_their_wall_clock_start() {
        let dir =
            std::env::temp_dir().join(format!("jungle-clear-old-trial-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("store.json");
        fs::write(
            &path,
            r#"{"trials":[{"id":1795919037198,"route_id":"blue-6","started_at":0.3,
                "kills":[80.0],"hits":[null],"status":"completed","marks":[],"recording":null}]}"#,
        )
        .unwrap();
        let mut store = Store::load(&path);
        assert_eq!(store.trials.len(), 1);
        assert_eq!(store.trials[0].started_at_ms, None);
        // Trials saved before champions were kept have none.
        assert_eq!(store.trials[0].champion, None);
        // Saving and loading again keeps the new field.
        store.trials[0].started_at_ms = Some(1_795_919_100_000);
        store.save(&path).unwrap();
        assert_eq!(
            Store::load(&path).trials[0].started_at_ms,
            Some(1_795_919_100_000)
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn trials_saved_before_exclusion_are_counted_and_exclusion_is_kept() {
        let dir =
            std::env::temp_dir().join(format!("jungle-clear-old-excluded-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("store.json");
        fs::write(
            &path,
            r#"{"trials":[{"id":1,"route_id":"blue-6","started_at":0.3,
                "kills":[80.0],"hits":[null],"status":"completed","marks":[],"recording":null}],
               "settings":{"stats":{"include_aborted":true}}}"#,
        )
        .unwrap();
        let mut store = Store::load(&path);
        assert!(!store.trials[0].excluded);
        // Settings saved before the trend have its defaults.
        assert_eq!(store.settings.trend, crate::trend::TrendFilter::default());
        store.set_excluded(1, true).unwrap();
        assert!(store.set_excluded(2, true).is_err());
        store.save(&path).unwrap();
        let mut store = Store::load(&path);
        assert!(store.trials[0].excluded);
        store.set_excluded(1, false).unwrap();
        assert!(!store.trials[0].excluded);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn settings_saved_before_the_trial_switch_keep_recording_trials() {
        let dir =
            std::env::temp_dir().join(format!("jungle-clear-old-settings-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("store.json");
        fs::write(&path, r#"{"settings":{"recording":{"enabled":false}}}"#).unwrap();
        let mut store = Store::load(&path);
        assert!(store.settings.record_trials);
        assert!(!store.settings.recording.enabled);
        // Turned off, it stays off on the next run.
        store.settings.record_trials = false;
        store.save(&path).unwrap();
        assert!(!Store::load(&path).settings.record_trials);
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

    fn store_with_reference() -> Store {
        Store {
            references: vec![Reference {
                id: "ref-1".into(),
                route_id: "red-6".into(),
                name: "お手本".into(),
                kills: vec![80.0, 95.0, 110.0, 130.0, 150.0, 165.0],
                fight_starts: vec![None; 6],
                fight_start_sources: vec![],
                video_url: None,
                video_anchor: None,
                video_offset: None,
                champion: None,
            }],
            ..Store::default()
        }
    }

    const NO_VIDEO: (&str, &str) = ("", "");

    fn texts(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }

    #[test]
    fn update_reference_keeps_the_source_of_an_unchanged_fight_start() {
        let mut store = store_with_reference();
        store.references[0].fight_starts = vec![Some(70.0), Some(85.0), None, None, None, None];
        store.references[0].fight_start_sources = vec![
            Some(StartSource::Mark),
            Some(StartSource::Hit),
            None,
            None,
            None,
            None,
        ];
        let times = texts(&["1:20", "1:35", "1:50", "2:10", "2:30", "2:45"]);
        let starts = texts(&["1:10.0", "1:26", "", "", "", ""]);
        store
            .update_reference("ref-1", "n".into(), "", &times, &starts, NO_VIDEO)
            .unwrap();
        let sources = &store.references[0].fight_start_sources;
        assert_eq!(sources[0], Some(StartSource::Mark));
        assert_eq!(sources[1], Some(StartSource::Manual));
        assert_eq!(sources[2], None);
    }

    #[test]
    fn update_reference_overwrites_in_place() {
        let mut store = store_with_reference();
        let times = texts(&["1:21", "1:36", "1:51", "2:11", "2:31", "2:46.5"]);
        let starts = texts(&["1:10", "", "", "", "", ""]);
        store
            .update_reference(
                "ref-1",
                "新しい名前".into(),
                " Talon ",
                &times,
                &starts,
                NO_VIDEO,
            )
            .unwrap();
        assert_eq!(store.references.len(), 1);
        let r = &store.references[0];
        assert_eq!((r.id.as_str(), r.route_id.as_str()), ("ref-1", "red-6"));
        assert_eq!(r.name, "新しい名前");
        assert_eq!(r.champion.as_deref(), Some("Talon"));
        assert_eq!(r.kills, [81.0, 96.0, 111.0, 131.0, 151.0, 166.5]);
        assert_eq!(r.fight_starts[0], Some(70.0));
        assert!(r.fight_starts[1..].iter().all(Option::is_none));
        assert_eq!(r.fight_start_sources[0], Some(StartSource::Manual));
        assert!(r.fight_start_sources[1..].iter().all(Option::is_none));
    }

    #[test]
    fn update_reference_rejects_unknown_id_and_bad_times() {
        let mut store = store_with_reference();
        let before = store.clone();
        let blank = texts(&["", "", "", "", "", ""]);
        let times = texts(&["1:21", "1:36", "1:51", "2:11", "2:31", "2:46"]);
        let late_start = texts(&["1:30", "", "", "", "", ""]);
        assert_eq!(
            store.update_reference("gone", "x".into(), "", &times, &blank, NO_VIDEO),
            Err("お手本が見つかりません".into())
        );
        assert_eq!(
            store.update_reference("ref-1", "x".into(), "", &times[..5], &blank[..5], NO_VIDEO),
            Err("キャンプの数だけ時刻を入れてください".into())
        );
        assert_eq!(
            store.update_reference("ref-1", "x".into(), "", &times, &late_start, NO_VIDEO),
            Err("殴り始めは、そのキャンプの撃破より前にしてください".into())
        );
        assert_eq!(store, before);
    }

    #[test]
    fn update_reference_sets_checks_and_clears_its_video() {
        let mut store = store_with_reference();
        let times = texts(&["1:20", "1:35", "1:50", "2:10", "2:30", "2:45"]);
        let blank = texts(&["", "", "", "", "", ""]);
        let video = ("https://youtu.be/dQw4w9WgXcQ?t=10", "1:02:03");
        store
            .update_reference("ref-1", "n".into(), "", &times, &blank, video)
            .unwrap();
        let r = &store.references[0];
        assert_eq!(
            r.video_url.as_deref(),
            Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ")
        );
        assert_eq!(r.video_anchor, Some(3723.0));

        // A bad URL or a missing anchor changes nothing.
        let before = store.clone();
        for video in [
            ("https://example.com/watch?v=dQw4w9WgXcQ", "1:00"),
            ("https://youtu.be/dQw4w9WgXcQ", ""),
        ] {
            assert!(
                store
                    .update_reference("ref-1", "x".into(), "", &times, &blank, video)
                    .is_err()
            );
        }
        assert_eq!(store, before);

        store
            .update_reference("ref-1", "n".into(), "", &times, &blank, ("", "1:00"))
            .unwrap();
        assert_eq!(store.references[0].video_url, None);
        assert_eq!(store.references[0].video_anchor, None);
    }

    #[test]
    fn reference_video_survives_a_save_and_old_files_load_without_one() {
        let dir = std::env::temp_dir().join(format!("jungle-clear-video-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("store.json");
        let mut store = store_with_reference();
        store.references[0].video_url = Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ".into());
        store.references[0].video_anchor = Some(250.5);
        store.references[0].champion = Some("Talon".into());
        store.save(&path).unwrap();
        assert_eq!(Store::load(&path), store);

        fs::write(
            &path,
            r#"{"references":[{"id":"ref-1","route_id":"red-6","name":"お手本","kills":[80.0],
                "fight_starts":[null],"fight_start_sources":[null]}]}"#,
        )
        .unwrap();
        let old = Store::load(&path);
        assert_eq!(old.references[0].video_url, None);
        assert_eq!(old.references[0].video_anchor, None);
        assert_eq!(old.references[0].champion, None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_video_offsets_load_as_anchors_on_the_same_moments() {
        let dir = std::env::temp_dir().join(format!("jungle-clear-offset-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("store.json");
        // Offset 3:15: in-game t is at t + 195 s in the video.
        fs::write(
            &path,
            r#"{"routes":[{"id":"gromp-2","name":"g","camps":["gromp","blue"]}],
                "references":[
                {"id":"start","route_id":"red-6","name":"a","kills":[80.0],"fight_starts":[58.5],
                 "video_url":"https://www.youtube.com/watch?v=dQw4w9WgXcQ","video_offset":195.0},
                {"id":"spawn","route_id":"red-6","name":"b","kills":[80.0],"fight_starts":[null],
                 "video_url":"https://www.youtube.com/watch?v=dQw4w9WgXcQ","video_offset":195.0},
                {"id":"gromp","route_id":"gromp-2","name":"c","kills":[80.0,95.0],
                 "video_url":"https://www.youtube.com/watch?v=dQw4w9WgXcQ","video_offset":195.0}]}"#,
        )
        .unwrap();
        let store = Store::load(&path);
        let anchors: Vec<_> = store.references.iter().map(|r| r.video_anchor).collect();
        // The first fight start, else the first camp's spawn (0:55, gromp 1:07).
        assert_eq!(anchors, [Some(253.5), Some(250.0), Some(262.0)]);
        assert!(store.references.iter().all(|r| r.video_offset.is_none()));

        store.save(&path).unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("video_offset"), "{saved}");
        assert_eq!(Store::load(&path), store);
        fs::remove_dir_all(dir).unwrap();
    }

    /// A blue-side full clear filed under red-6 by mistake, with hits and marks.
    fn misfiled_full_clear() -> Trial {
        Trial {
            id: 7,
            route_id: "red-6".into(),
            started_at: 1000.0,
            started_at_ms: Some(1_795_000_000_000),
            kills: vec![1080.0, 1100.0, 1120.0, 1140.0, 1160.0, 1180.0],
            hits: vec![Some(1056.0), None, Some(1102.0), None, None, None],
            status: TrialStatus::Completed,
            marks: vec![
                Mark {
                    kind: MarkKind::AttackStart,
                    game_time: 1085.0,
                    camp: Some(1),
                },
                Mark {
                    kind: MarkKind::LeaveStart,
                    game_time: 1119.0,
                    camp: Some(2),
                },
            ],
            recording: Some("rec".into()),
            champion: Some("Talon".into()),
            excluded: false,
        }
    }

    fn custom_route(id: &str, camps: Vec<Camp>) -> Route {
        Route {
            id: id.into(),
            name: id.into(),
            camps,
            builtin: false,
        }
    }

    #[test]
    fn reroute_renames_camps_in_kill_order_and_moves_the_stats() {
        use crate::compare::trial_rows;
        use crate::stats::route_stats;
        let mut store = Store {
            trials: vec![misfiled_full_clear()],
            ..Store::default()
        };
        let before = store.trials[0].clone();
        store.reroute_trial(7, "blue-6").unwrap();
        let trial = &store.trials[0];
        assert_eq!(trial.route_id, "blue-6");
        // Kills, hits, marks (by camp index) and the recording stay as they were.
        assert_eq!(
            Trial {
                route_id: "red-6".into(),
                ..trial.clone()
            },
            before
        );
        let blue = store.route("blue-6").unwrap();
        let rows = trial_rows(&blue.camps, trial, None);
        let camps: Vec<_> = rows.iter().map(|r| r.camp).collect();
        assert_eq!(camps, blue.camps);
        assert_eq!(rows[0].kill, Some(80.0));
        // The attack start on the second kill is gromp's now.
        assert_eq!(trial.fight_starts()[1], Some(1085.0));

        let count = |route: &str| {
            let camps = store.route(route).unwrap().camps;
            route_stats(
                route,
                &camps,
                &store.trials,
                None,
                &StatsFilter::default(),
                0,
            )
            .trials
        };
        assert_eq!((count("red-6"), count("blue-6")), (0, 1));
    }

    #[test]
    fn reroute_refuses_routes_that_would_drop_kills_marks_or_completion() {
        use Camp::*;
        let mut store = Store {
            routes: vec![
                custom_route("five", vec![Blue, Gromp, Wolves, Raptors, Red]),
                custom_route(
                    "seven",
                    vec![Blue, Gromp, Wolves, Raptors, Red, Krugs, Scuttle],
                ),
                custom_route("two", vec![Blue, Gromp]),
                custom_route("three", vec![Blue, Gromp, Wolves]),
            ],
            trials: vec![misfiled_full_clear()],
            ..Store::default()
        };
        let before = store.clone();
        // A completed trial needs as many camps as kills.
        for route in ["five", "seven"] {
            assert!(store.reroute_trial(7, route).is_err(), "{route}");
        }
        assert_eq!(
            store.reroute_trial(8, "blue-6"),
            Err("試行が見つかりません".into())
        );
        assert_eq!(
            store.reroute_trial(7, "gone"),
            Err("ルートが見つかりません".into())
        );
        assert_eq!(store, before);

        // An aborted one fits any route with room for its kills and marks.
        store.trials[0].status = TrialStatus::Aborted;
        store.trials[0].kills.truncate(3);
        store.trials[0].hits.truncate(3);
        assert!(store.reroute_trial(7, "two").is_err());
        store.trials[0].marks[1].camp = Some(3); // a mark on the 4th camp
        assert!(store.reroute_trial(7, "three").is_err());
        assert_eq!(
            store.routes_for(&store.trials[0]),
            ["blue-6", "five", "seven"]
        );
        store.reroute_trial(7, "five").unwrap();
        assert_eq!(store.trials[0].route_id, "five");
        assert_eq!(store.trials[0].status, TrialStatus::Aborted);
    }

    #[test]
    fn deleting_a_trial_keeps_the_reference_made_from_it() {
        let mut store = Store {
            trials: vec![trial(1, TrialStatus::Completed), misfiled_full_clear()],
            ..Store::default()
        };
        let reference = store.trials[1]
            .to_reference("ref-7".into(), "n".into())
            .unwrap();
        store.references.push(reference.clone());
        store.selected_reference = Some("ref-7".into());
        store.delete_trial(7).unwrap();
        assert_eq!(store.trials.len(), 1);
        assert_eq!(store.trials[0].id, 1);
        assert_eq!(store.references, [reference]);
        assert_eq!(store.selected_reference.as_deref(), Some("ref-7"));
        assert_eq!(store.delete_trial(7), Err("試行が見つかりません".into()));
    }

    #[test]
    fn old_store_trials_can_be_rerouted_deleted_and_saved() {
        let dir = std::env::temp_dir().join(format!("jungle-clear-edit-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("store.json");
        // Saved before hits, marks' camps, wall-clock starts and champions.
        fs::write(
            &path,
            r#"{"trials":[
                {"id":1,"route_id":"red-6","started_at":0.0,"kills":[60.0,80.0],"status":"aborted",
                 "marks":[{"kind":"attack_start","game_time":61.0}]},
                {"id":2,"route_id":"red-6","started_at":0.0,"kills":[60.0],"status":"aborted"}]}"#,
        )
        .unwrap();
        let mut store = Store::load(&path);
        assert!(path.exists());
        // The mark saved without a camp belongs to the second camp's segment.
        store.reroute_trial(1, "blue-6").unwrap();
        store.delete_trial(2).unwrap();
        store.save(&path).unwrap();
        let loaded = Store::load(&path);
        assert_eq!(loaded, store);
        assert_eq!(loaded.trials.len(), 1);
        assert_eq!(loaded.trials[0].route_id, "blue-6");
        assert_eq!(loaded.trials[0].fight_starts(), [None, Some(61.0)]);
        fs::remove_dir_all(dir).unwrap();
    }

    fn reference_without_starts() -> Reference {
        store_with_reference().references.remove(0)
    }

    /// A user-made route "mine" with two trials on it and one elsewhere.
    fn store_with_custom_route() -> Store {
        use Camp::*;
        let on = |id: u64, route: &str| Trial {
            route_id: route.into(),
            ..trial(id, TrialStatus::Aborted)
        };
        Store {
            routes: vec![
                custom_route("mine", vec![Blue, Gromp, Wolves]),
                custom_route("other", vec![Red, Krugs]),
            ],
            trials: vec![on(1, "mine"), on(2, "red-6"), on(3, "mine")],
            ..Store::default()
        }
    }

    #[test]
    fn a_route_can_always_be_renamed() {
        let mut store = store_with_custom_route();
        store.references.push(Reference {
            route_id: "mine".into(),
            ..reference_without_starts()
        });
        store.rename_route("mine", "  青始動 3  ").unwrap();
        let route = store.route("mine").unwrap();
        assert_eq!(route.name, "青始動 3");
        assert_eq!(route.camps.len(), 3);
        assert_eq!(store.trials.len(), 3);
        assert_eq!(
            store.rename_route("mine", " "),
            Err("ルート名を入れてください".into())
        );
        assert_eq!(
            store.rename_route("red-6", "x"),
            Err("組み込みのルートは変えられません".into())
        );
        assert_eq!(
            store.rename_route("gone", "x"),
            Err("ルートが見つかりません".into())
        );
    }

    #[test]
    fn a_used_route_keeps_its_camps() {
        use Camp::*;
        let mut store = store_with_custom_route();
        let before = store.clone();
        assert_eq!(
            store.reorder_route("mine", vec![Gromp, Blue]),
            Err(
                "試行 2 件が使っているので、キャンプの順番を直せません。名前だけなら変えられます"
                    .into()
            )
        );
        assert!(store.reorder_route("blue-6", vec![Gromp]).is_err());
        store.references.push(Reference {
            route_id: "other".into(),
            name: "プロ".into(),
            ..reference_without_starts()
        });
        assert_eq!(
            store.reorder_route("other", vec![Krugs, Red]),
            Err("お手本「プロ」が使っているので、キャンプの順番を直せません。名前だけなら変えられます".into())
        );
        store.references.clear();
        assert_eq!(store, before);

        assert!(store.reorder_route("other", vec![]).is_err());
        store
            .reorder_route("other", vec![Krugs, Red, Raptors])
            .unwrap();
        assert_eq!(store.route("other").unwrap().camps, [Krugs, Red, Raptors]);
    }

    #[test]
    fn deleting_a_route_with_trials_needs_them_gone_too() {
        let mut store = store_with_custom_route();
        store.selected_route = Some("mine".into());
        let before = store.clone();
        assert_eq!(
            store.delete_route("mine", false),
            Err("試行 2 件が使っているので消せません。試行を別のルートへ移すか、試行ごと消してください".into())
        );
        assert_eq!(store, before);
        store.delete_route("mine", true).unwrap();
        assert!(store.route("mine").is_none());
        let left: Vec<_> = store.trials.iter().map(|t| t.id).collect();
        assert_eq!(left, [2]);
        assert_eq!(store.selected_route, None);
        // An unused route goes without asking for its trials.
        store.delete_route("other", false).unwrap();
        assert!(store.routes.is_empty());
        assert!(store.delete_route("red-6", true).is_err());
    }

    #[test]
    fn a_route_with_a_reference_is_never_deleted() {
        let mut store = store_with_custom_route();
        store.references.push(Reference {
            route_id: "mine".into(),
            name: "プロ".into(),
            ..reference_without_starts()
        });
        let before = store.clone();
        assert_eq!(
            store.delete_route("mine", true),
            Err("お手本「プロ」が使っているので消せません。お手本を先に消すか、別のルートで作り直してください".into())
        );
        assert_eq!(store, before);
        assert_eq!(
            store.route_use("mine").describe(),
            "試行 2 件、お手本「プロ」"
        );
    }

    #[test]
    fn old_store_routes_can_be_edited_and_saved() {
        use Camp::*;
        let dir = std::env::temp_dir().join(format!("jungle-clear-route-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("store.json");
        // Saved before `builtin` was stored.
        fs::write(
            &path,
            r#"{"routes":[{"id":"custom-1","name":"a","camps":["blue","gromp"]},
                {"id":"custom-2","name":"b","camps":["red"]}],
                "trials":[{"id":1,"route_id":"custom-2","started_at":0.0,"kills":[60.0],"status":"aborted"}],
                "selected_route":"custom-1"}"#,
        )
        .unwrap();
        let mut store = Store::load(&path);
        store.rename_route("custom-1", "青").unwrap();
        store.reorder_route("custom-1", vec![Gromp, Blue]).unwrap();
        assert!(store.reorder_route("custom-2", vec![Krugs]).is_err());
        store.delete_route("custom-2", true).unwrap();
        store.save(&path).unwrap();
        let loaded = Store::load(&path);
        assert_eq!(loaded, store);
        assert_eq!(loaded.routes.len(), 1);
        assert_eq!(loaded.routes[0].name, "青");
        assert_eq!(loaded.routes[0].camps, [Gromp, Blue]);
        assert!(loaded.trials.is_empty());
        fs::remove_dir_all(dir).unwrap();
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
