//! How a route's clear time moved over its completed trials: each trial's
//! clear time in the order played, the first `n` against the latest `n`, and
//! the same per segment.

use serde::{Deserialize, Serialize};

use crate::compare::{Times, split_rows, trial_rows};
use crate::model::{Camp, Reference, Trial, TrialStatus};
use crate::stats::{ChampionFilter, champion_matches};

/// What the trend shows. Saved with the settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrendFilter {
    /// The route, `None` for the selected one.
    pub route: Option<String>,
    pub champion: ChampionFilter,
    /// How many trials the first and the recent averages take.
    pub n: u32,
    /// The reference to compare with. `None`, or one that is not on the
    /// route, falls back to the selected reference when it is on the route,
    /// else to the route's first.
    pub reference: Option<String>,
}

impl Default for TrendFilter {
    fn default() -> Self {
        Self {
            route: None,
            champion: ChampionFilter::All,
            n: 3,
            reference: None,
        }
    }
}

/// The trial played last: the latest wall-clock start, or without any, the
/// last saved. Trials saved before the start was kept are older than any
/// that has one.
pub fn latest_trial(trials: &[Trial]) -> Option<&Trial> {
    trials
        .iter()
        .enumerate()
        .max_by_key(|(i, t)| (t.started_at_ms, *i))
        .map(|(_, t)| t)
}

impl TrendFilter {
    /// Where the trend opens when the app starts: the route and champion of
    /// the trial played last, with the reference left to fall back on that
    /// route. `n` stays as chosen. Without trials nothing changes.
    pub fn open_at(&mut self, latest: Option<&Trial>) {
        let Some(trial) = latest else { return };
        self.route = Some(trial.route_id.clone());
        self.champion = trial
            .champion
            .clone()
            .map_or(ChampionFilter::All, ChampionFilter::Is);
        self.reference = None;
    }
}

/// One completed trial on the trend.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TrendTrial {
    pub id: u64,
    /// 1-based place among the trials of the trend, excluded ones included,
    /// in the order they were played.
    pub number: usize,
    /// `None` for trials saved before the wall-clock start was kept.
    pub started_at_ms: Option<u64>,
    pub champion: Option<String>,
    /// The last kill, seconds since the trial began.
    pub clear: f64,
    /// Seconds from the previous kill (the first: from its camp's spawn) to
    /// each kill.
    pub segments: Vec<f64>,
    pub excluded: bool,
}

/// One segment of the trend table. Averages are over the counted trials.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SegmentTrend {
    pub camp: Camp,
    pub first: Option<f64>,
    pub recent: Option<f64>,
    /// `recent - first`: negative means faster now.
    pub change: Option<f64>,
    pub best: Option<f64>,
    pub reference: Option<f64>,
    /// `recent - reference`: positive means still behind.
    pub recent_vs_reference: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Trend {
    /// Completed trials of the route the champion filter keeps, excluded
    /// ones included, in the order played.
    pub trials: Vec<TrendTrial>,
    /// Of `trials`, how many are not excluded: the ones every number counts.
    pub counted: usize,
    /// Completed trials the champion filter keeps that hold a kill before
    /// its camp spawned (misdetected by older builds). They are left out.
    pub early_kills: usize,
    /// Trials in each of the first and the recent averages: the filter's
    /// `n`, at most half of `counted` so that the two never share a trial.
    /// 0 with fewer than two counted trials.
    pub n: usize,
    pub first: Option<f64>,
    pub recent: Option<f64>,
    /// `recent - first`.
    pub change: Option<f64>,
    pub best_id: Option<u64>,
    pub best: Option<f64>,
    pub latest_id: Option<u64>,
    /// The reference's clear time (its last kill).
    pub reference: Option<f64>,
    /// `best - reference`.
    pub best_vs_reference: Option<f64>,
    pub segments: Vec<SegmentTrend>,
    /// Champions of the route's completed trials, for the filter.
    pub champions: Vec<String>,
    /// Whether some completed trial of the route has no champion.
    pub has_unknown_champion: bool,
}

fn mean(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

fn min(values: impl Iterator<Item = f64>) -> Option<f64> {
    values.fold(None, |m, v| Some(m.map_or(v, |m: f64| m.min(v))))
}

/// The trend of `route_id`'s trials (in the order they were played) that
/// `filter` keeps, against `reference`. Only trials that finished the route
/// count: aborted, running, and those with a kill before its camp spawned do
/// not.
pub fn route_trend(
    route_id: &str,
    camps: &[Camp],
    trials: &[Trial],
    reference: Option<&Reference>,
    filter: &TrendFilter,
) -> Trend {
    let completed: Vec<&Trial> = trials
        .iter()
        .filter(|t| {
            t.route_id == route_id
                && t.status == TrialStatus::Completed
                && t.kills.len() == camps.len()
                && !camps.is_empty()
        })
        .collect();
    let mut champions: Vec<String> = completed
        .iter()
        .filter_map(|t| t.champion.clone())
        .collect();
    champions.sort();
    champions.dedup();
    let has_unknown_champion = completed.iter().any(|t| t.champion.is_none());

    let chosen: Vec<&Trial> = completed
        .into_iter()
        .filter(|t| champion_matches(&filter.champion, t.champion.as_deref()))
        .collect();
    let early_kills = chosen
        .iter()
        .filter(|t| t.spawned_kills(camps) < t.kills.len())
        .count();
    let shown: Vec<TrendTrial> = chosen
        .into_iter()
        .filter(|t| t.spawned_kills(camps) == t.kills.len())
        .enumerate()
        .map(|(i, t)| {
            let rows = trial_rows(camps, t, None);
            TrendTrial {
                id: t.id,
                number: i + 1,
                started_at_ms: t.started_at_ms,
                champion: t.champion.clone(),
                clear: rows.last().and_then(|r| r.kill).unwrap_or_default(),
                segments: rows.iter().map(|r| r.segment.unwrap_or_default()).collect(),
                excluded: t.excluded,
            }
        })
        .collect();

    let counted: Vec<&TrendTrial> = shown.iter().filter(|t| !t.excluded).collect();
    let n = (filter.n as usize).min(counted.len() / 2);
    let first_n = &counted[..n];
    let recent_n = &counted[counted.len() - n..];
    let avg = |set: &[&TrendTrial], get: &dyn Fn(&TrendTrial) -> f64| {
        mean(&set.iter().map(|t| get(t)).collect::<Vec<_>>())
    };
    let diff = |a: Option<f64>, b: Option<f64>| a.zip(b).map(|(a, b)| a - b);

    let ref_rows = reference.map(|r| {
        let times = Times {
            kills: &r.kills,
            hits: &[],
            leaves: &[],
        };
        split_rows(camps, Times::default(), Some(times))
    });
    let segments = camps
        .iter()
        .enumerate()
        .map(|(i, &camp)| {
            let get = |t: &TrendTrial| t.segments[i];
            let first = avg(first_n, &get);
            let recent = avg(recent_n, &get);
            let reference = ref_rows
                .as_ref()
                .and_then(|rows| rows.get(i))
                .and_then(|r| r.ref_segment);
            SegmentTrend {
                camp,
                first,
                recent,
                change: diff(recent, first),
                best: min(counted.iter().map(|t| get(t))),
                reference,
                recent_vs_reference: diff(recent, reference),
            }
        })
        .collect();

    let best = counted
        .iter()
        .fold(None::<&TrendTrial>, |best, t| match best {
            Some(b) if b.clear <= t.clear => Some(b),
            _ => Some(t),
        });
    let first = avg(first_n, &|t| t.clear);
    let recent = avg(recent_n, &|t| t.clear);
    let reference_clear = ref_rows
        .as_ref()
        .and_then(|rows| rows.last())
        .and_then(|r| r.ref_kill);
    Trend {
        counted: counted.len(),
        early_kills,
        n,
        first,
        recent,
        change: diff(recent, first),
        best_id: best.map(|t| t.id),
        best: best.map(|t| t.clear),
        latest_id: counted.last().map(|t| t.id),
        reference: reference_clear,
        best_vs_reference: diff(best.map(|t| t.clear), reference_clear),
        segments,
        champions,
        has_unknown_champion,
        trials: shown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Camp::*;

    const CAMPS: [Camp; 3] = [Blue, Gromp, Wolves];

    fn close(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-9)
    }

    /// A trial started 1000 s into the game with kills on the in-game clock.
    fn trial(id: u64, kills: &[f64]) -> Trial {
        Trial {
            id,
            route_id: "r".into(),
            started_at: 1000.0,
            started_at_ms: Some(id * 1000),
            kills: kills.iter().map(|k| k + 1000.0).collect(),
            hits: vec![None; kills.len()],
            status: if kills.len() == CAMPS.len() {
                TrialStatus::Completed
            } else {
                TrialStatus::Aborted
            },
            marks: Vec::new(),
            recording: None,
            champion: Some("Talon".into()),
            excluded: false,
        }
    }

    /// Clear times 130, 128, ..., one per id, with the same 25 s and 20 s
    /// second and third segments; blue's segment is what changes.
    fn steady(ids: std::ops::RangeInclusive<u64>) -> Vec<Trial> {
        ids.map(|id| {
            let blue = 87.0 - 2.0 * id as f64;
            trial(id, &[blue, blue + 25.0, blue + 45.0])
        })
        .collect()
    }

    fn trend(trials: &[Trial], filter: &TrendFilter) -> Trend {
        route_trend("r", &CAMPS, trials, None, filter)
    }

    #[test]
    fn first_and_recent_average_n_trials_each() {
        // Clears 130, 128, 126, 124, 122, 120, 118.
        let trials = steady(1..=7);
        let t = trend(&trials, &TrendFilter::default());
        assert_eq!((t.counted, t.n), (7, 3));
        assert!(close(t.first, 128.0));
        assert!(close(t.recent, 120.0));
        assert!(close(t.change, -8.0));
        assert_eq!(
            (t.best_id, t.best, t.latest_id),
            (Some(7), Some(118.0), Some(7))
        );
        assert_eq!(
            t.trials.iter().map(|t| t.number).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5, 6, 7]
        );
        assert!(close(Some(t.trials[0].clear), 130.0));

        let two = trend(
            &trials,
            &TrendFilter {
                n: 2,
                ..TrendFilter::default()
            },
        );
        assert_eq!(two.n, 2);
        assert!(close(two.first, 129.0));
        assert!(close(two.recent, 119.0));
    }

    #[test]
    fn segments_run_from_the_previous_kill() {
        let trials = steady(1..=6);
        let t = trend(&trials, &TrendFilter::default());
        // Blue's segment runs from its 0:55 spawn: 30, 28, ... 20.
        assert_eq!(t.trials[0].segments, [30.0, 25.0, 20.0]);
        let blue = &t.segments[0];
        assert!(close(blue.first, 28.0));
        assert!(close(blue.recent, 22.0));
        assert!(close(blue.change, -6.0));
        assert!(close(blue.best, 20.0));
        let gromp = &t.segments[1];
        assert!(close(gromp.change, 0.0));
        assert_eq!(gromp.reference, None);
        assert_eq!(gromp.recent_vs_reference, None);
    }

    #[test]
    fn best_segments_come_from_any_trial() {
        let trials = [
            trial(1, &[80.0, 100.0, 125.0]),
            trial(2, &[85.0, 103.0, 121.0]),
        ];
        let t = trend(&trials, &TrendFilter::default());
        assert_eq!(t.best_id, Some(2));
        assert!(close(t.segments[0].best, 25.0));
        assert!(close(t.segments[1].best, 18.0));
        assert!(close(t.segments[2].best, 18.0));
    }

    #[test]
    fn excluded_trials_are_listed_but_not_counted() {
        let mut trials = steady(1..=6);
        // A misdetected old trial and an accident with a 50 s segment.
        trials[0].excluded = true;
        trials[5].kills[2] += 50.0;
        trials[5].excluded = true;
        let t = trend(&trials, &TrendFilter::default());
        assert_eq!(t.trials.len(), 6);
        assert!(t.trials[0].excluded && t.trials[5].excluded);
        assert_eq!((t.counted, t.n), (4, 2));
        // Counted: trials 2..=5, clears 128, 126, 124, 122.
        assert!(close(t.first, 127.0));
        assert!(close(t.recent, 123.0));
        assert_eq!((t.best_id, t.latest_id), (Some(5), Some(5)));
        assert!(close(t.segments[2].best, 20.0));
        assert!(close(t.segments[0].recent, 23.0));
    }

    #[test]
    fn one_or_two_completed_trials() {
        assert_eq!(trend(&[], &TrendFilter::default()).counted, 0);
        let none = trend(&[], &TrendFilter::default());
        assert_eq!((none.best, none.latest_id, none.first), (None, None, None));
        assert!(none.segments.iter().all(|s| s.best.is_none()));

        let trials = steady(1..=2);
        let one = trend(&trials[..1], &TrendFilter::default());
        assert_eq!((one.counted, one.n), (1, 0));
        assert_eq!((one.first, one.recent, one.change), (None, None, None));
        assert_eq!((one.best_id, one.latest_id), (Some(1), Some(1)));
        assert!(close(one.segments[0].best, 30.0));
        assert_eq!(one.segments[0].first, None);

        let two = trend(&trials, &TrendFilter::default());
        assert_eq!(two.n, 1);
        assert!(close(two.first, 130.0));
        assert!(close(two.recent, 128.0));
    }

    #[test]
    fn only_completed_trials_count() {
        let mut trials = steady(1..=3);
        trials.push(trial(4, &[60.0, 85.0]));
        let mut running = trial(5, &[60.0, 85.0, 105.0]);
        running.status = TrialStatus::InProgress;
        trials.push(running);
        // Completed, but blue "died" 1.3 s in: an older build's misdetection.
        trials.push(trial(6, &[1.3, 80.0, 100.0]));
        let mut other = trial(7, &[60.0, 85.0, 105.0]);
        other.route_id = "other".into();
        trials.push(other);
        let t = trend(&trials, &TrendFilter::default());
        assert_eq!(t.trials.iter().map(|t| t.id).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(t.early_kills, 1);
    }

    #[test]
    fn trials_without_a_date_keep_the_order_they_were_played() {
        let mut trials = steady(1..=3);
        trials[0].started_at_ms = None;
        trials[1].started_at_ms = None;
        let t = trend(&trials, &TrendFilter::default());
        assert_eq!(
            t.trials
                .iter()
                .map(|t| (t.id, t.started_at_ms))
                .collect::<Vec<_>>(),
            [(1, None), (2, None), (3, Some(3000))]
        );
    }

    #[test]
    fn filters_by_champion_and_keeps_the_choices() {
        let mut trials = steady(1..=4);
        trials[1].champion = Some("Kayn".into());
        trials[2].champion = None;
        let by = |champion| {
            trend(
                &trials,
                &TrendFilter {
                    champion,
                    ..TrendFilter::default()
                },
            )
        };
        let talon = by(ChampionFilter::Is("Talon".into()));
        assert_eq!(
            talon
                .trials
                .iter()
                .map(|t| (t.id, t.number))
                .collect::<Vec<_>>(),
            [(1, 1), (4, 2)]
        );
        assert_eq!(talon.champions, ["Kayn", "Talon"]);
        assert!(talon.has_unknown_champion);
        assert_eq!(by(ChampionFilter::Unknown).trials[0].id, 3);
        assert_eq!(by(ChampionFilter::All).counted, 4);
    }

    #[test]
    fn compares_with_the_reference_clear_and_segments() {
        let reference = Reference {
            id: "ref".into(),
            route_id: "r".into(),
            name: "n".into(),
            kills: vec![75.0, 98.0, 117.0],
            fight_starts: vec![],
            fight_start_sources: vec![],
            video_url: None,
            video_anchor: None,
            video_offset: None,
            champion: None,
        };
        let trials = steady(1..=6);
        let t = route_trend(
            "r",
            &CAMPS,
            &trials,
            Some(&reference),
            &TrendFilter::default(),
        );
        assert_eq!(t.reference, Some(117.0));
        // Best 120.
        assert!(close(t.best_vs_reference, 3.0));
        let blue = &t.segments[0];
        assert!(close(blue.reference, 20.0));
        assert!(close(blue.recent_vs_reference, 2.0));
        let gromp = &t.segments[1];
        assert!(close(gromp.reference, 23.0));
        assert!(close(gromp.recent_vs_reference, 2.0));
    }

    #[test]
    fn latest_trial_is_by_date_then_by_the_order_saved() {
        let mut trials = steady(1..=3);
        assert_eq!(latest_trial(&[]).map(|t| t.id), None);
        // Dated 1000, 2000, 3000.
        assert_eq!(latest_trial(&trials).map(|t| t.id), Some(3));
        // A trial moved up in the file still loses to a later date.
        trials.swap(0, 2);
        assert_eq!(latest_trial(&trials).map(|t| t.id), Some(3));
        // Undated trials are older than any dated one.
        trials.push(Trial {
            started_at_ms: None,
            ..trial(4, &[60.0, 85.0, 105.0])
        });
        assert_eq!(latest_trial(&trials).map(|t| t.id), Some(3));
        // Without any date, the last saved.
        for t in &mut trials {
            t.started_at_ms = None;
        }
        assert_eq!(latest_trial(&trials).map(|t| t.id), Some(4));
    }

    #[test]
    fn opens_at_the_latest_trials_route_and_champion() {
        let mut filter = TrendFilter {
            route: Some("blue-6".into()),
            champion: ChampionFilter::Unknown,
            n: 5,
            reference: Some("ref-blue".into()),
        };
        filter.open_at(None);
        assert_eq!(filter.route.as_deref(), Some("blue-6"));
        let mut last = trial(1, &[60.0]);
        last.route_id = "red-6".into();
        filter.open_at(Some(&last));
        assert_eq!(
            filter,
            TrendFilter {
                route: Some("red-6".into()),
                champion: ChampionFilter::Is("Talon".into()),
                n: 5,
                reference: None,
            }
        );
        // A trial without a champion shows every champion.
        last.champion = None;
        filter.open_at(Some(&last));
        assert_eq!(filter.champion, ChampionFilter::All);
    }

    #[test]
    fn filter_saved_before_has_defaults_and_round_trips() {
        let filter: TrendFilter = serde_json::from_str("{}").unwrap();
        assert_eq!(filter, TrendFilter::default());
        assert_eq!(filter.n, 3);
        let filter = TrendFilter {
            route: Some("red-6".into()),
            champion: ChampionFilter::Is("Talon".into()),
            n: 5,
            reference: Some("ref-1".into()),
        };
        let json = serde_json::to_string(&filter).unwrap();
        assert_eq!(serde_json::from_str::<TrendFilter>(&json).unwrap(), filter);
    }
}
