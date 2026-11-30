use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::capture::RecordSettings;
use crate::model::{
    Reference, Route, Trial, TrialStatus, builtin_routes, manual_sources, parse_champion,
    parse_reference_times, parse_reference_video,
};
use crate::stats::StatsFilter;
use crate::tracker::DetectConfig;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub detect: DetectConfig,
    /// What the stats count, as last chosen.
    pub stats: StatsFilter,
    /// Whether and how the game is recorded.
    pub recording: RecordSettings,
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
    use crate::model::{Mark, MarkKind, StartSource};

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

    #[test]
    fn active_route_falls_back_to_first_preset() {
        let store = Store {
            selected_route: Some("gone".into()),
            ..Store::default()
        };
        assert_eq!(store.active_route().id, "red-6");
    }
}
