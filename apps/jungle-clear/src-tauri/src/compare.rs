use serde::Serialize;

use crate::model::{Camp, Reference, Trial};

/// One line of the split table.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SplitRow {
    pub camp: Camp,
    /// In-game time of the kill: seconds since the trial began.
    pub kill: Option<f64>,
    /// Time since the previous kill (or since the first camp spawned).
    pub segment: Option<f64>,
    /// In-game time the champion started taking damage at this camp, the
    /// stand-in for the first attack.
    pub hit: Option<f64>,
    /// `hit` minus the previous kill (or the first spawn), 0 when the camp was
    /// already hitting back before the previous kill.
    pub travel: Option<f64>,
    /// `segment - travel`: from the hit to the kill.
    pub fight: Option<f64>,
    pub ref_kill: Option<f64>,
    pub ref_segment: Option<f64>,
    pub ref_travel: Option<f64>,
    pub ref_fight: Option<f64>,
    /// `segment - ref_segment`, which equals how much `total_delta` grew over
    /// this segment: positive means the gap to the reference widened.
    pub segment_delta: Option<f64>,
    /// `kill - ref_kill`: positive means behind overall.
    pub total_delta: Option<f64>,
    /// `hit - ref_hit`: how far behind the reference the camp was reached.
    pub hit_delta: Option<f64>,
    /// `travel - ref_travel` and `fight - ref_fight`. They add up to
    /// `segment_delta`, so they say where the cumulative delta grew.
    pub travel_delta: Option<f64>,
    pub fight_delta: Option<f64>,
}

/// Kill and hit times of one run, in in-game seconds (since the game or the
/// last reset). `hits[i]` belongs to `kills[i]`; it may be shorter or hold
/// `None` where the hit is unknown.
#[derive(Clone, Copy, Debug, Default)]
pub struct Times<'a> {
    pub kills: &'a [f64],
    pub hits: &'a [Option<f64>],
}

/// Per-camp split of one run.
struct Split {
    kill: f64,
    segment: f64,
    hit: Option<f64>,
    travel: Option<f64>,
    fight: Option<f64>,
}

fn splits(times: Times, clear_start: f64) -> Vec<Split> {
    times
        .kills
        .iter()
        .enumerate()
        .map(|(i, &kill)| {
            let from = if i == 0 {
                clear_start
            } else {
                times.kills[i - 1]
            };
            let hit = times.hits.get(i).copied().flatten();
            // A hit before `from` means the camps overlapped: no travel at all.
            // (`min`, not `clamp`: a kill before the first spawn must not panic.)
            let travel = hit.map(|h| (h - from).max(0.0).min(kill - from));
            Split {
                kill,
                segment: kill - from,
                hit,
                travel,
                fight: travel.map(|t| kill - from - t),
            }
        })
        .collect()
}

/// The first segment runs from the first camp's spawn.
pub fn split_rows(camps: &[Camp], own: Times, reference: Option<Times>) -> Vec<SplitRow> {
    let clear_start = camps.first().map_or(0.0, |c| c.first_spawn());
    let own = splits(own, clear_start);
    let refs = splits(reference.unwrap_or_default(), clear_start);
    let diff = |a: Option<f64>, b: Option<f64>| a.zip(b).map(|(a, b)| a - b);
    camps
        .iter()
        .enumerate()
        .map(|(i, &camp)| {
            let o = own.get(i);
            let r = refs.get(i);
            let segment = o.map(|o| o.segment);
            let ref_segment = r.map(|r| r.segment);
            let kill = o.map(|o| o.kill);
            let ref_kill = r.map(|r| r.kill);
            let hit = o.and_then(|o| o.hit);
            let travel = o.and_then(|o| o.travel);
            let fight = o.and_then(|o| o.fight);
            let ref_travel = r.and_then(|r| r.travel);
            let ref_fight = r.and_then(|r| r.fight);
            SplitRow {
                camp,
                kill,
                segment,
                hit,
                travel,
                fight,
                ref_kill,
                ref_segment,
                ref_travel,
                ref_fight,
                segment_delta: diff(segment, ref_segment),
                total_delta: diff(kill, ref_kill),
                hit_delta: diff(hit, r.and_then(|r| r.hit)),
                travel_delta: diff(travel, ref_travel),
                fight_delta: diff(fight, ref_fight),
            }
        })
        .collect()
}

/// The split table of a trial against `reference`, on the in-game clock.
/// Attack-start marks set on the recording take the place of hits.
pub fn trial_rows(camps: &[Camp], trial: &Trial, reference: Option<&Reference>) -> Vec<SplitRow> {
    let rel = |t: f64| t - trial.started_at;
    let kills: Vec<f64> = trial.kills.iter().map(|&k| rel(k)).collect();
    let hits: Vec<Option<f64>> = trial.fight_starts().iter().map(|h| h.map(rel)).collect();
    let own = Times {
        kills: &kills,
        hits: &hits,
    };
    let reference = reference.map(|r| Times {
        kills: &r.kills,
        hits: &r.fight_starts,
    });
    split_rows(camps, own, reference)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Camp::*;

    fn close(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-9)
    }

    fn kills(kills: &[f64]) -> Times<'_> {
        Times { kills, hits: &[] }
    }

    #[test]
    fn segments_and_deltas() {
        let rows = split_rows(
            &[Blue, Gromp, Wolves],
            kills(&[67.0, 76.0]),
            Some(kills(&[65.6, 74.3, 85.0])),
        );
        assert!(close(rows[0].segment, 12.0));
        assert!(close(rows[0].segment_delta, 1.4));
        assert!(close(rows[1].segment, 9.0));
        assert!(close(rows[1].segment_delta, 0.3));
        assert!(close(rows[1].total_delta, 1.7));
        assert_eq!(rows[2].kill, None);
        assert!(close(rows[2].ref_segment, 10.7));
        assert_eq!(rows[2].segment_delta, None);
    }

    #[test]
    fn segment_delta_is_the_change_in_total_delta() {
        let rows = split_rows(
            &[Red, Krugs, Raptors],
            kills(&[60.0, 75.5, 90.0]),
            Some(kills(&[61.0, 74.0, 91.5])),
        );
        let mut previous = 0.0;
        for row in &rows {
            let total = row.total_delta.unwrap();
            assert!(close(row.segment_delta, total - previous));
            previous = total;
        }
    }

    #[test]
    fn gromp_start_counts_from_its_later_spawn() {
        let rows = split_rows(&[Gromp, Blue], kills(&[80.0, 100.0]), None);
        assert!(close(rows[0].segment, 13.0));
        assert!(close(rows[1].segment, 20.0));
    }

    #[test]
    fn no_reference() {
        let rows = split_rows(&[Blue], kills(&[65.0]), None);
        assert!(close(rows[0].segment, 10.0));
        assert_eq!(rows[0].segment_delta, None);
        assert_eq!(rows[0].hit, None);
        assert_eq!(rows[0].travel, None);
        assert_eq!(rows[0].fight, None);
    }

    #[test]
    fn travel_and_fight_add_up_to_the_segment() {
        let rows = split_rows(
            &[Blue, Gromp, Wolves],
            Times {
                kills: &[78.7, 99.0, 121.3],
                hits: &[Some(55.9), Some(81.0), Some(103.8)],
            },
            None,
        );
        // Blue counts from its spawn at 0:55.
        assert!(close(rows[0].travel, 0.9));
        assert!(close(rows[0].fight, 22.8));
        assert!(close(rows[1].travel, 2.3));
        assert!(close(rows[1].fight, 18.0));
        for row in &rows {
            let sum = row.travel.unwrap() + row.fight.unwrap();
            assert!(close(row.segment, sum), "{row:?}");
        }
    }

    #[test]
    fn hit_before_the_previous_kill_has_no_travel() {
        let rows = split_rows(
            &[Raptors, Red],
            Times {
                kills: &[143.0, 165.0],
                hits: &[Some(127.0), Some(140.0)],
            },
            None,
        );
        assert!(close(rows[1].travel, 0.0));
        assert!(close(rows[1].fight, 22.0));
    }

    #[test]
    fn missing_hit_leaves_travel_and_fight_empty() {
        let rows = split_rows(
            &[Blue, Gromp],
            Times {
                kills: &[78.0, 99.0],
                hits: &[None, Some(81.0)],
            },
            None,
        );
        assert_eq!(rows[0].travel, None);
        assert!(close(rows[0].segment, 23.0));
        assert!(close(rows[1].travel, 3.0));
    }

    #[test]
    fn hit_delta_needs_reference_hits() {
        let own = Times {
            kills: &[78.0, 99.0],
            hits: &[Some(56.0), Some(81.0)],
        };
        let rows = split_rows(&[Blue, Gromp], own, Some(kills(&[77.0, 97.0])));
        assert!(close(rows[1].total_delta, 2.0));
        assert_eq!(rows[1].hit_delta, None);
        assert_eq!(rows[1].ref_travel, None);
        let rows = split_rows(
            &[Blue, Gromp],
            own,
            Some(Times {
                kills: &[77.0, 97.0],
                hits: &[Some(55.5), Some(79.0)],
            }),
        );
        assert!(close(rows[1].hit_delta, 2.0));
        assert!(close(rows[1].ref_travel, 2.0));
        assert!(close(rows[1].ref_fight, 18.0));
    }

    #[test]
    fn travel_and_fight_deltas_split_the_segment_delta() {
        let rows = split_rows(
            &[Blue, Gromp, Wolves],
            Times {
                kills: &[78.0, 99.0, 120.0],
                hits: &[Some(56.0), Some(81.0), None],
            },
            Some(Times {
                kills: &[77.0, 97.0, 118.0],
                hits: &[Some(55.5), Some(79.0), Some(100.0)],
            }),
        );
        // Gromp: travel 3.0 vs 2.0, fight 18.0 vs 18.0.
        assert!(close(rows[1].travel_delta, 1.0));
        assert!(close(rows[1].fight_delta, 0.0));
        for row in &rows[..2] {
            let sum = row.travel_delta.unwrap() + row.fight_delta.unwrap();
            assert!(close(row.segment_delta, sum), "{row:?}");
        }
        // Wolves has no own hit, so only the segment compares.
        assert!(close(rows[2].segment_delta, 0.0));
        assert_eq!(rows[2].travel_delta, None);
        assert_eq!(rows[2].fight_delta, None);
        assert_eq!(rows[2].hit_delta, None);
    }

    #[test]
    fn deltas_need_hits_on_both_sides() {
        let rows = split_rows(
            &[Blue],
            kills(&[78.0]),
            Some(Times {
                kills: &[77.0],
                hits: &[Some(55.5)],
            }),
        );
        assert!(close(rows[0].ref_travel, 0.5));
        assert_eq!(rows[0].travel_delta, None);
        assert_eq!(rows[0].fight_delta, None);
        assert_eq!(rows[0].hit_delta, None);
    }
}
