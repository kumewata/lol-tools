//! Per-camp personal best, mean and spread over the trials of one route.

use serde::{Deserialize, Serialize};

use crate::compare::{Times, split_rows, trial_rows};
use crate::model::{Camp, Reference, Trial, TrialStatus};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Which champion's trials to count.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChampionFilter {
    #[default]
    All,
    /// Trials whose champion is not known.
    Unknown,
    Is(String),
}

/// Which trials to count, by when they were played.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Period {
    #[default]
    All,
    /// Started since the last local midnight. Trials with no wall-clock
    /// start are left out.
    Today,
    /// The latest `n` of the trials the other filters keep.
    Last(u32),
}

/// What the stats count. Saved with the settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatsFilter {
    pub champion: ChampionFilter,
    pub period: Period,
    /// Count aborted trials up to the camps they reached. Completed trials
    /// always count; a trial still running never does.
    pub include_aborted: bool,
}

/// Best, mean and spread of one kind of time over the trials that have it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Summary {
    pub count: usize,
    pub best: f64,
    pub mean: f64,
    /// Sample standard deviation (n - 1), `None` with a single value.
    pub sd: Option<f64>,
}

/// `None` without any value.
pub fn summarize(values: &[f64]) -> Option<Summary> {
    let n = values.len();
    if n == 0 {
        return None;
    }
    let mean = values.iter().sum::<f64>() / n as f64;
    let sd = (n > 1).then(|| {
        let squares: f64 = values.iter().map(|v| (v - mean).powi(2)).sum();
        (squares / (n - 1) as f64).sqrt()
    });
    Some(Summary {
        count: n,
        best: values.iter().copied().fold(f64::INFINITY, f64::min),
        mean,
        sd,
    })
}

/// One camp of the stats table, on the in-game clock.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CampStats {
    pub camp: Camp,
    /// Kill time since the trial began (cumulative).
    pub kill: Option<Summary>,
    /// Time since the previous kill (or the first camp's spawn).
    pub segment: Option<Summary>,
    /// Over the trials with a fight start at this camp only.
    pub travel: Option<Summary>,
    pub fight: Option<Summary>,
    pub ref_kill: Option<f64>,
    pub ref_segment: Option<f64>,
    /// `kill.mean - ref_kill` and `kill.best - ref_kill`: the cumulative
    /// delta of an average and of the best run (positive means behind).
    pub kill_mean_delta: Option<f64>,
    pub kill_best_delta: Option<f64>,
    /// `segment.mean - ref_segment`.
    pub segment_mean_delta: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Stats {
    /// Trials counted.
    pub trials: usize,
    /// Of `trials`, how many were aborted (or stopped at a kill before its
    /// camp spawned).
    pub aborted: usize,
    /// Trials under the champion and period filters that hold a kill before
    /// its camp spawned (shop gold read as a kill by older builds). They
    /// count only up to that kill.
    pub early_kills: usize,
    /// Trials under the champion and period filters left out by hand
    /// (`Trial::excluded`).
    pub excluded: usize,
    pub rows: Vec<CampStats>,
    /// Row whose segment varies the most (largest `segment.sd`). The
    /// cumulative spread mostly grows camp by camp, so it would always name
    /// the last camp.
    pub most_variable: Option<usize>,
    /// Champions of the route's finished trials, for the filter.
    pub champions: Vec<String>,
    /// Whether some finished trial of the route has no champion.
    pub has_unknown_champion: bool,
}

/// Local midnight before `now_ms`, for a clock `utc_offset_min` minutes ahead of UTC.
pub fn local_day_start(now_ms: u64, utc_offset_min: i32) -> u64 {
    let offset = i64::from(utc_offset_min) * 60_000;
    let local = now_ms as i64 + offset;
    (local - local.rem_euclid(DAY_MS) - offset).max(0) as u64
}

pub fn champion_matches(filter: &ChampionFilter, champion: Option<&str>) -> bool {
    match filter {
        ChampionFilter::All => true,
        ChampionFilter::Unknown => champion.is_none(),
        ChampionFilter::Is(name) => champion == Some(name.as_str()),
    }
}

/// Stats of `route_id`'s trials (in the order they were played) that
/// `filter` keeps, against `reference`. `today_start_ms` is where "today"
/// begins (see `local_day_start`).
pub fn route_stats(
    route_id: &str,
    camps: &[Camp],
    trials: &[Trial],
    reference: Option<&Reference>,
    filter: &StatsFilter,
    today_start_ms: u64,
) -> Stats {
    let finished: Vec<&Trial> = trials
        .iter()
        .filter(|t| t.route_id == route_id && t.status != TrialStatus::InProgress)
        .collect();
    let mut champions: Vec<String> = finished.iter().filter_map(|t| t.champion.clone()).collect();
    champions.sort();
    champions.dedup();
    let has_unknown_champion = finished.iter().any(|t| t.champion.is_none());

    let chosen: Vec<&Trial> = finished
        .into_iter()
        .filter(|t| champion_matches(&filter.champion, t.champion.as_deref()))
        .filter(|t| match filter.period {
            Period::Today => t.started_at_ms.is_some_and(|ms| ms >= today_start_ms),
            Period::All | Period::Last(_) => true,
        })
        .collect();
    // Trials left out by hand count nowhere, not even in "last n".
    let excluded = chosen.iter().filter(|t| t.excluded).count();
    let chosen: Vec<&Trial> = chosen.into_iter().filter(|t| !t.excluded).collect();
    // A trial with a kill before its camp spawned counts only up to that kill:
    // as an aborted trial when it reached a camp before it, else not at all.
    let reached = |t: &Trial| t.spawned_kills(camps);
    let completed = |t: &Trial| t.status == TrialStatus::Completed && reached(t) == t.kills.len();
    let early_kills = chosen.iter().filter(|t| reached(t) < t.kills.len()).count();
    let mut counted: Vec<&Trial> = chosen
        .into_iter()
        .filter(|t| completed(t) || (filter.include_aborted && reached(t) > 0))
        .collect();
    // "Last n" counts the trials kept so far: completed ones, plus the
    // aborted ones when they are included.
    if let Period::Last(n) = filter.period {
        counted.drain(..counted.len().saturating_sub(n as usize));
    }

    let splits: Vec<_> = counted.iter().map(|t| trial_rows(camps, t, None)).collect();
    let ref_rows = reference.map(|r| {
        let times = Times {
            kills: &r.kills,
            hits: &r.fight_starts,
            leaves: &[],
        };
        split_rows(camps, Times::default(), Some(times))
    });
    let diff = |a: Option<f64>, b: Option<f64>| a.zip(b).map(|(a, b)| a - b);
    let rows: Vec<CampStats> = camps
        .iter()
        .enumerate()
        .map(|(i, &camp)| {
            let values = |get: fn(&crate::compare::SplitRow) -> Option<f64>| {
                summarize(
                    &splits
                        .iter()
                        .filter_map(|rows| rows.get(i).and_then(get))
                        .collect::<Vec<_>>(),
                )
            };
            let kill = values(|r| r.kill);
            let segment = values(|r| r.segment);
            let reference = ref_rows.as_ref().and_then(|rows| rows.get(i));
            let ref_kill = reference.and_then(|r| r.ref_kill);
            let ref_segment = reference.and_then(|r| r.ref_segment);
            CampStats {
                camp,
                travel: values(|r| r.travel),
                fight: values(|r| r.fight),
                ref_kill,
                ref_segment,
                kill_mean_delta: diff(kill.map(|s| s.mean), ref_kill),
                kill_best_delta: diff(kill.map(|s| s.best), ref_kill),
                segment_mean_delta: diff(segment.map(|s| s.mean), ref_segment),
                kill,
                segment,
            }
        })
        .collect();
    let most_variable = rows
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.segment.and_then(|s| s.sd).map(|sd| (i, sd)))
        .fold(None::<(usize, f64)>, |best, (i, sd)| match best {
            Some((_, b)) if b >= sd => best,
            _ => Some((i, sd)),
        })
        .map(|(i, _)| i);
    Stats {
        trials: counted.len(),
        aborted: counted.iter().filter(|t| !completed(t)).count(),
        early_kills,
        excluded,
        rows,
        most_variable,
        champions,
        has_unknown_champion,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Mark, MarkKind};
    use Camp::*;

    const CAMPS: [Camp; 3] = [Blue, Gromp, Wolves];

    fn close(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-9)
    }

    /// A trial on the in-game clock (started at 0) with `kills`; completed
    /// when it reached all three camps.
    fn trial(id: u64, kills: &[f64], champion: Option<&str>) -> Trial {
        Trial {
            id,
            route_id: "r".into(),
            started_at: 0.0,
            started_at_ms: Some(id * 1000),
            kills: kills.to_vec(),
            hits: vec![None; kills.len()],
            status: if kills.len() == CAMPS.len() {
                TrialStatus::Completed
            } else {
                TrialStatus::Aborted
            },
            marks: Vec::new(),
            recording: None,
            champion: champion.map(str::to_string),
            excluded: false,
        }
    }

    fn stats(trials: &[Trial], filter: &StatsFilter) -> Stats {
        route_stats("r", &CAMPS, trials, None, filter, 0)
    }

    #[test]
    fn summary_of_none_one_and_several_values() {
        assert_eq!(summarize(&[]), None);
        let one = summarize(&[80.0]).unwrap();
        assert_eq!(
            (one.count, one.best, one.mean, one.sd),
            (1, 80.0, 80.0, None)
        );
        let s = summarize(&[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]).unwrap();
        assert_eq!((s.count, s.best, s.mean), (8, 2.0, 5.0));
        // Sample SD: sqrt(32 / 7).
        assert!(close(s.sd, (32.0f64 / 7.0).sqrt()));
    }

    #[test]
    fn no_trials_give_empty_rows() {
        let s = stats(&[], &StatsFilter::default());
        assert_eq!(s.trials, 0);
        assert_eq!(s.rows.len(), 3);
        assert!(
            s.rows
                .iter()
                .all(|r| r.kill.is_none() && r.segment.is_none())
        );
        assert_eq!(s.most_variable, None);
    }

    #[test]
    fn one_trial_has_no_spread() {
        let s = stats(
            &[trial(1, &[78.0, 99.0, 121.0], None)],
            &StatsFilter::default(),
        );
        assert_eq!(s.trials, 1);
        let blue = s.rows[0].kill.unwrap();
        assert_eq!((blue.best, blue.mean, blue.sd), (78.0, 78.0, None));
        // Blue's segment runs from its 0:55 spawn.
        assert!(close(s.rows[0].segment.map(|s| s.mean), 23.0));
        assert_eq!(s.most_variable, None);
    }

    #[test]
    fn aborted_trials_count_up_to_the_camps_they_reached_when_asked() {
        let trials = [
            trial(1, &[78.0, 99.0, 121.0], None),
            trial(2, &[80.0, 103.0], None),
            trial(3, &[76.0, 98.0, 118.0], None),
        ];
        let completed = stats(&trials, &StatsFilter::default());
        assert_eq!((completed.trials, completed.aborted), (2, 0));
        assert_eq!(completed.rows[1].kill.unwrap().count, 2);
        assert!(close(completed.rows[1].kill.map(|s| s.mean), 98.5));

        let all = stats(
            &trials,
            &StatsFilter {
                include_aborted: true,
                ..StatsFilter::default()
            },
        );
        assert_eq!((all.trials, all.aborted), (3, 1));
        assert_eq!(all.rows[1].kill.unwrap().count, 3);
        assert!(close(all.rows[1].kill.map(|s| s.mean), 100.0));
        assert!(close(all.rows[1].segment.map(|s| s.best), 21.0));
        // The last camp (the overall time) has only the completed runs.
        let total = all.rows[2].kill.unwrap();
        assert_eq!((total.count, total.best), (2, 118.0));
    }

    #[test]
    fn running_trials_never_count() {
        let mut running = trial(1, &[78.0], None);
        running.status = TrialStatus::InProgress;
        let s = stats(
            &[running],
            &StatsFilter {
                include_aborted: true,
                ..StatsFilter::default()
            },
        );
        assert_eq!(s.trials, 0);
    }

    #[test]
    fn travel_and_fight_count_only_trials_with_a_fight_start() {
        let mut marked = trial(1, &[78.0, 99.0, 121.0], None);
        marked.hits = vec![Some(56.0), None, None];
        let mut by_mark = trial(2, &[80.0, 101.0, 124.0], None);
        by_mark.marks.push(Mark {
            kind: MarkKind::AttackStart,
            game_time: 58.0,
            camp: Some(0),
        });
        let plain = trial(3, &[79.0, 100.0, 122.0], None);
        let s = stats(&[marked, by_mark, plain], &StatsFilter::default());
        let blue = &s.rows[0];
        assert_eq!(blue.segment.unwrap().count, 3);
        let travel = blue.travel.unwrap();
        assert_eq!(travel.count, 2);
        assert!(close(Some(travel.mean), 2.0));
        assert!(close(blue.fight.map(|f| f.mean), 22.0));
        assert_eq!(s.rows[1].travel, None);
    }

    #[test]
    fn filters_by_champion() {
        let trials = [
            trial(1, &[78.0, 99.0, 121.0], Some("Talon")),
            trial(2, &[80.0, 101.0, 124.0], Some("Kayn")),
            trial(3, &[79.0, 100.0, 122.0], None),
            trial(4, &[77.0, 98.0, 120.0], Some("Talon")),
        ];
        let by = |champion| {
            stats(
                &trials,
                &StatsFilter {
                    champion,
                    ..StatsFilter::default()
                },
            )
        };
        let all = by(ChampionFilter::All);
        assert_eq!(all.trials, 4);
        assert_eq!(all.champions, ["Kayn", "Talon"]);
        assert!(all.has_unknown_champion);
        let talon = by(ChampionFilter::Is("Talon".into()));
        assert_eq!(talon.trials, 2);
        assert!(close(talon.rows[2].kill.map(|s| s.mean), 120.5));
        // The choices do not shrink with the filter.
        assert_eq!(talon.champions, ["Kayn", "Talon"]);
        let unknown = by(ChampionFilter::Unknown);
        assert_eq!(unknown.trials, 1);
        assert_eq!(unknown.rows[0].kill.map(|s| s.best), Some(79.0));
    }

    #[test]
    fn filters_by_period() {
        let mut old = trial(1, &[90.0, 110.0, 130.0], None);
        old.started_at_ms = None;
        let trials = [
            old,
            trial(5, &[78.0, 99.0, 121.0], None),
            trial(6, &[80.0, 101.0, 124.0], None),
            trial(7, &[79.0, 100.0, 122.0], None),
        ];
        let by = |period| {
            route_stats(
                "r",
                &CAMPS,
                &trials,
                None,
                &StatsFilter {
                    period,
                    ..StatsFilter::default()
                },
                6000,
            )
        };
        assert_eq!(by(Period::All).trials, 4);
        let today = by(Period::Today);
        assert_eq!(today.trials, 2);
        assert_eq!(today.rows[0].kill.map(|s| s.best), Some(79.0));
        let last = by(Period::Last(2));
        assert_eq!(last.trials, 2);
        assert!(close(last.rows[2].kill.map(|s| s.mean), 123.0));
        assert_eq!(by(Period::Last(10)).trials, 4);
    }

    #[test]
    fn most_variable_camp_is_by_segment_spread() {
        // Wolves' segment swings by 4 s; blue's by 1 s. Cumulatively wolves
        // also carries blue's spread, so its kill SD would be larger anyway.
        let trials = [
            trial(1, &[78.0, 99.0, 117.0], None),
            trial(2, &[79.0, 100.0, 122.0], None),
        ];
        let s = stats(&trials, &StatsFilter::default());
        assert_eq!(s.most_variable, Some(2));
        let trials = [
            trial(1, &[76.0, 99.0, 120.0], None),
            trial(2, &[81.0, 101.0, 122.0], None),
        ];
        assert_eq!(
            stats(&trials, &StatsFilter::default()).most_variable,
            Some(0)
        );
    }

    #[test]
    fn deltas_to_the_reference_use_the_mean_and_the_best() {
        let reference = Reference {
            id: "ref".into(),
            route_id: "r".into(),
            name: "n".into(),
            kills: vec![77.0, 97.0, 118.0],
            fight_starts: vec![],
            fight_start_sources: vec![],
            video_url: None,
            video_anchor: None,
            video_offset: None,
            champion: None,
        };
        let trials = [
            trial(1, &[78.0, 99.0, 121.0], None),
            trial(2, &[80.0, 101.0, 125.0], None),
        ];
        let s = route_stats(
            "r",
            &CAMPS,
            &trials,
            Some(&reference),
            &StatsFilter::default(),
            0,
        );
        let wolves = &s.rows[2];
        assert_eq!(wolves.ref_kill, Some(118.0));
        assert!(close(wolves.kill_mean_delta, 5.0));
        assert!(close(wolves.kill_best_delta, 3.0));
        // Segments: own 22 and 24, reference 21.
        assert!(close(wolves.ref_segment, 21.0));
        assert!(close(wolves.segment_mean_delta, 2.0));
    }

    #[test]
    fn other_routes_are_left_out() {
        let mut other = trial(1, &[78.0, 99.0, 121.0], Some("Talon"));
        other.route_id = "other".into();
        let s = stats(&[other], &StatsFilter::default());
        assert_eq!(s.trials, 0);
        assert!(s.champions.is_empty());
    }

    #[test]
    fn excluded_trials_count_nowhere_not_even_in_last_n() {
        let mut botched = trial(3, &[90.0, 140.0, 170.0], None);
        botched.excluded = true;
        let trials = [
            trial(1, &[78.0, 99.0, 121.0], None),
            trial(2, &[80.0, 101.0, 124.0], None),
            botched,
        ];
        let all = stats(&trials, &StatsFilter::default());
        assert_eq!((all.trials, all.excluded), (2, 1));
        assert_eq!(
            all.rows[2].kill.map(|s| (s.count, s.best)),
            Some((2, 121.0))
        );
        assert!(close(all.rows[2].kill.map(|s| s.mean), 122.5));
        // The latest one is the excluded trial, so "last 1" is trial 2.
        let last = stats(
            &trials,
            &StatsFilter {
                period: Period::Last(1),
                ..StatsFilter::default()
            },
        );
        assert_eq!(last.trials, 1);
        assert_eq!(last.rows[2].kill.map(|s| s.best), Some(124.0));
        // An excluded trial keeps its champion in the filter's choices.
        let mut talon = trial(4, &[78.0, 99.0, 121.0], Some("Talon"));
        talon.excluded = true;
        assert_eq!(
            stats(&[talon], &StatsFilter::default()).champions,
            ["Talon"]
        );
    }

    #[test]
    fn kills_before_the_camp_spawned_are_left_out() {
        // Two bad aborted trials like the ones older builds recorded (blue
        // "killed" 1.3 s and 11.7 s in), an ordinary aborted trial, and a
        // completed one whose first kill was a refund.
        let trials = [
            trial(1, &[78.0, 99.0, 121.0], None),
            trial(2, &[1.3], None),
            trial(3, &[11.7, 80.0], None),
            trial(4, &[79.0], None),
            trial(5, &[4.3, 79.0, 100.0], None),
        ];
        let completed = stats(&trials, &StatsFilter::default());
        assert_eq!((completed.trials, completed.early_kills), (1, 3));
        assert_eq!(completed.rows[0].kill.map(|s| s.best), Some(78.0));

        let all = stats(
            &trials,
            &StatsFilter {
                include_aborted: true,
                ..StatsFilter::default()
            },
        );
        // Trial 4 counts; 2, 3 and 5 reached no real camp.
        assert_eq!((all.trials, all.aborted), (2, 1));
        let blue = all.rows[0].kill.unwrap();
        assert_eq!((blue.count, blue.best, blue.mean), (2, 78.0, 78.5));
        assert!(all.rows[0].segment.is_some_and(|s| s.best > 0.0));
        assert_eq!(all.rows[1].kill.unwrap().count, 1);
        assert_eq!(all.early_kills, 3);
    }

    #[test]
    fn early_kills_on_a_red_start_route_are_left_out_of_last_n() {
        let route = crate::model::builtin_routes()
            .into_iter()
            .find(|r| r.id == "red-6")
            .unwrap();
        let red_trial = |id: u64, kills: &[f64], status| Trial {
            route_id: route.id.clone(),
            status,
            ..trial(id, kills, None)
        };
        let trials = [
            red_trial(
                1,
                &[60.0, 80.0, 100.0, 120.0, 140.0, 160.0],
                TrialStatus::Completed,
            ),
            red_trial(2, &[62.0], TrialStatus::Aborted),
            // Like trials[17]: aborted with a kill before any camp is up.
            red_trial(3, &[40.0], TrialStatus::Aborted),
        ];
        let s = route_stats(
            &route.id,
            &route.camps,
            &trials,
            None,
            &StatsFilter {
                period: Period::Last(2),
                include_aborted: true,
                ..StatsFilter::default()
            },
            0,
        );
        // Trial 3 has no real kill, so the latest two are trials 1 and 2.
        assert_eq!((s.trials, s.aborted, s.early_kills), (2, 1, 1));
        assert_eq!(s.rows[0].kill.map(|k| (k.count, k.best)), Some((2, 60.0)));
    }

    #[test]
    fn last_n_counts_the_trials_kept_by_the_aborted_switch() {
        let trials = [
            trial(1, &[78.0, 99.0, 121.0], None),
            trial(2, &[80.0, 101.0, 124.0], None),
            trial(3, &[79.0], None),
        ];
        let last = |include_aborted| {
            stats(
                &trials,
                &StatsFilter {
                    period: Period::Last(2),
                    include_aborted,
                    ..StatsFilter::default()
                },
            )
        };
        // Completed only: the latest two completed trials.
        assert_eq!((last(false).trials, last(false).aborted), (2, 0));
        // With aborted ones: the latest two of all, so trial 1 drops out.
        let with = last(true);
        assert_eq!((with.trials, with.aborted), (2, 1));
        assert_eq!(with.rows[0].kill.map(|s| s.best), Some(79.0));
    }

    #[test]
    fn day_starts_at_local_midnight() {
        // 2026-11-30 01:30 in UTC+9 is 2026-11-29 16:30 UTC.
        let now = 1_795_969_800_000; // 2026-11-29T16:30:00Z
        let start = local_day_start(now, 9 * 60);
        assert_eq!(start, 1_795_964_400_000); // 2026-11-29T15:00:00Z
        assert_eq!(local_day_start(now, 0), 1_795_910_400_000);
    }

    #[test]
    fn filter_saved_before_has_defaults_and_round_trips() {
        let filter: StatsFilter = serde_json::from_str("{}").unwrap();
        assert_eq!(filter, StatsFilter::default());
        let filter = StatsFilter {
            champion: ChampionFilter::Is("Talon".into()),
            period: Period::Last(10),
            include_aborted: true,
        };
        let json = serde_json::to_string(&filter).unwrap();
        assert_eq!(
            json,
            r#"{"champion":{"is":"Talon"},"period":{"last":10},"include_aborted":true}"#
        );
        assert_eq!(serde_json::from_str::<StatsFilter>(&json).unwrap(), filter);
    }
}
