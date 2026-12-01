use serde::Serialize;

use crate::model::{Camp, Reference, StartSource, Trial};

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
    /// Where `hit` came from: an attack-start mark or the detected hit.
    pub start_source: Option<StartSource>,
    /// `hit` minus the previous kill (or the first spawn), 0 when the camp was
    /// already hitting back before the previous kill.
    pub travel: Option<f64>,
    /// `segment - travel`: from the hit to the kill.
    pub fight: Option<f64>,
    /// In-game time the champion started leaving this camp for the next (the
    /// leave-start mark), at or before `kill`.
    pub leave: Option<f64>,
    /// `kill - leave`: how long before this camp died the champion already
    /// headed for the next. Not part of any segment.
    pub overlap: Option<f64>,
    /// `hit - leave` of the previous camp, 0 when this camp was hit before
    /// leaving the previous one: the real walk to this camp. It equals the
    /// previous `overlap` plus `travel` unless this camp was hit before the
    /// previous kill.
    pub actual_travel: Option<f64>,
    pub ref_kill: Option<f64>,
    /// In-game time the reference's fight at this camp began.
    pub ref_hit: Option<f64>,
    /// Where `ref_hit` came from, `None` when unknown (older references).
    pub ref_start_source: Option<StartSource>,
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

/// Kill, hit and leave times of one run, in in-game seconds (since the game
/// or the last reset). `hits[i]` and `leaves[i]` belong to `kills[i]`; they
/// may be shorter or hold `None` where the time is unknown.
#[derive(Clone, Copy, Debug, Default)]
pub struct Times<'a> {
    pub kills: &'a [f64],
    pub hits: &'a [Option<f64>],
    pub leaves: &'a [Option<f64>],
}

/// Per-camp split of one run.
struct Split {
    kill: f64,
    segment: f64,
    hit: Option<f64>,
    travel: Option<f64>,
    fight: Option<f64>,
    leave: Option<f64>,
    overlap: Option<f64>,
    actual_travel: Option<f64>,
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
            let leave = times.leaves.get(i).copied().flatten();
            let left_previous = i
                .checked_sub(1)
                .and_then(|p| times.leaves.get(p).copied().flatten());
            Split {
                kill,
                segment: kill - from,
                hit,
                travel,
                fight: travel.map(|t| kill - from - t),
                leave,
                overlap: leave.map(|l| kill - l),
                // Hitting this camp before leaving the previous one is no walk.
                actual_travel: hit.zip(left_previous).map(|(h, l)| (h - l).max(0.0)),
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
            let ref_hit = r.and_then(|r| r.hit);
            SplitRow {
                camp,
                kill,
                segment,
                hit,
                start_source: None,
                travel,
                fight,
                leave: o.and_then(|o| o.leave),
                overlap: o.and_then(|o| o.overlap),
                actual_travel: o.and_then(|o| o.actual_travel),
                ref_kill,
                ref_hit,
                ref_start_source: None,
                ref_segment,
                ref_travel,
                ref_fight,
                segment_delta: diff(segment, ref_segment),
                total_delta: diff(kill, ref_kill),
                hit_delta: diff(hit, ref_hit),
                travel_delta: diff(travel, ref_travel),
                fight_delta: diff(fight, ref_fight),
            }
        })
        .collect()
}

/// The split table of a trial against `reference`, on the in-game clock.
/// Attack-start marks set on the recording take the place of hits, and
/// leave-start marks give the overlap. References have no leave starts.
/// Kills before their camp spawned (see `Trial::spawned_kills`) and every
/// kill after them are left out, as if the trial had stopped there.
pub fn trial_rows(camps: &[Camp], trial: &Trial, reference: Option<&Reference>) -> Vec<SplitRow> {
    let rel = |t: f64| t - trial.started_at;
    let kills: Vec<f64> = trial.kills[..trial.spawned_kills(camps)]
        .iter()
        .map(|&k| rel(k))
        .collect();
    let rel_all = |ts: Vec<Option<f64>>| ts.into_iter().map(|t| t.map(rel)).collect::<Vec<_>>();
    let starts = trial.sourced_fight_starts();
    let hits: Vec<_> = starts.iter().map(|s| s.map(|(t, _)| rel(t))).collect();
    let leaves = rel_all(trial.leave_starts());
    let own = Times {
        kills: &kills,
        hits: &hits,
        leaves: &leaves,
    };
    let ref_times = reference.map(|r| Times {
        kills: &r.kills,
        hits: &r.fight_starts,
        leaves: &[],
    });
    let mut rows = split_rows(camps, own, ref_times);
    for (i, row) in rows.iter_mut().enumerate() {
        row.start_source = row
            .hit
            .and(starts.get(i).copied().flatten())
            .map(|(_, src)| src);
        row.ref_start_source = row
            .ref_hit
            .and(reference)
            .and_then(|r| r.fight_start_sources.get(i).copied().flatten());
    }
    rows
}

/// Deltas this small are noise: without an attack-start mark the fight start
/// is the first hit taken, about 0.7 s after the first attack.
pub const NOISE: f64 = 0.5;

/// Which part of a segment the time was lost in. `Segment` when the segment
/// cannot be split (no fight start on one side).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LossPart {
    Travel,
    Fight,
    Segment,
}

/// The segment where the cumulative delta grew the most.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Loss {
    /// Index of the row (camp) in the split table.
    pub index: usize,
    pub part: LossPart,
    /// The delta of `part`: seconds lost to the reference there.
    pub seconds: f64,
    pub segment_delta: f64,
}

/// The row with the largest `segment_delta`, named by the larger of its
/// travel and fight deltas. `None` when no segment lost more than `NOISE`.
pub fn biggest_loss(rows: &[SplitRow]) -> Option<Loss> {
    let (index, row, segment_delta) = rows
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.segment_delta.map(|d| (i, r, d)))
        .max_by(|a, b| a.2.total_cmp(&b.2))?;
    if segment_delta <= NOISE {
        return None;
    }
    let (part, seconds) = match (row.travel_delta, row.fight_delta) {
        (Some(t), Some(f)) if t >= f => (LossPart::Travel, t),
        (Some(_), Some(f)) => (LossPart::Fight, f),
        _ => (LossPart::Segment, segment_delta),
    };
    Some(Loss {
        index,
        part,
        seconds,
        segment_delta,
    })
}

/// The overall delta split into travel and fight: the sum of each part's
/// delta over the segments that can be split. `unsplit` is the sum of the
/// segments that cannot (no fight start on one side), so
/// `travel + fight + unsplit = total`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Breakdown {
    /// The latest cumulative delta: the sum of the segment deltas so far.
    pub total: f64,
    pub travel: f64,
    pub fight: f64,
    pub unsplit: f64,
}

/// `None` without any segment to compare.
pub fn breakdown(rows: &[SplitRow]) -> Option<Breakdown> {
    let mut sum = None::<Breakdown>;
    for r in rows {
        let Some(d) = r.segment_delta else { continue };
        let b = sum.get_or_insert(Breakdown {
            total: 0.0,
            travel: 0.0,
            fight: 0.0,
            unsplit: 0.0,
        });
        b.total += d;
        match (r.travel_delta, r.fight_delta) {
            (Some(t), Some(f)) => {
                b.travel += t;
                b.fight += f;
            }
            _ => b.unsplit += d,
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::MarkKind;
    use Camp::*;

    fn close(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-9)
    }

    fn kills(kills: &[f64]) -> Times<'_> {
        Times {
            kills,
            ..Times::default()
        }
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
                leaves: &[],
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
                leaves: &[],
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
                leaves: &[],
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
            leaves: &[],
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
                leaves: &[],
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
                leaves: &[],
            },
            Some(Times {
                kills: &[77.0, 97.0, 118.0],
                hits: &[Some(55.5), Some(79.0), Some(100.0)],
                leaves: &[],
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
                leaves: &[],
            }),
        );
        assert!(close(rows[0].ref_travel, 0.5));
        assert_eq!(rows[0].travel_delta, None);
        assert_eq!(rows[0].fight_delta, None);
        assert_eq!(rows[0].hit_delta, None);
    }

    #[test]
    fn overlap_is_kill_minus_leave_and_actual_travel_runs_from_the_leave() {
        let rows = split_rows(
            &[Raptors, Red, Krugs],
            Times {
                kills: &[100.0, 125.0, 150.0],
                hits: &[Some(80.0), Some(103.0), Some(128.0)],
                leaves: &[Some(98.5), None, Some(149.0)],
            },
            None,
        );
        assert!(close(rows[0].leave, 98.5));
        assert!(close(rows[0].overlap, 1.5));
        assert_eq!(rows[0].actual_travel, None);
        // Red: 103 - 98.5 = overlap 1.5 + travel 3.0.
        assert!(close(rows[1].actual_travel, 4.5));
        assert!(close(rows[1].travel, 3.0));
        // No mark on red: no overlap, and krugs has no actual travel.
        assert_eq!(rows[1].leave, None);
        assert_eq!(rows[1].overlap, None);
        assert_eq!(rows[2].actual_travel, None);
        assert!(close(rows[2].overlap, 1.0));
    }

    #[test]
    fn hitting_the_next_camp_before_the_previous_kill() {
        // Red is hit 3.5 s before the raptors die. Left at 95: walked 1.5 s.
        let (kills, hits) = ([100.0, 120.0], [Some(80.0), Some(96.5)]);
        let times = |leaves| Times {
            kills: &kills,
            hits: &hits,
            leaves,
        };
        let rows = split_rows(&[Raptors, Red], times(&[Some(95.0), None]), None);
        assert!(close(rows[1].travel, 0.0));
        assert!(close(rows[0].overlap, 5.0));
        assert!(close(rows[1].actual_travel, 1.5));
        // Hit red before leaving the raptors at all: no walk.
        let rows = split_rows(&[Raptors, Red], times(&[Some(97.0), None]), None);
        assert!(close(rows[1].actual_travel, 0.0));
    }

    #[test]
    fn next_camp_marked_before_the_previous_kill() {
        use crate::model::TrialStatus;
        let mut trial = Trial {
            id: 1,
            route_id: "red-6".into(),
            started_at: 1000.0,
            started_at_ms: None,
            kills: vec![1100.0, 1120.0],
            hits: vec![Some(1081.0), Some(1100.5)],
            status: TrialStatus::Completed,
            marks: Vec::new(),
            recording: None,
            champion: None,
            excluded: false,
        };
        // Raptors attacked at 80, left at 95, red attacked at 96.5 (Shift+A
        // and a second A both put it on red), raptors died at 100.
        trial
            .set_mark(MarkKind::AttackStart, 1080.0, false, 2)
            .unwrap();
        trial
            .set_mark(MarkKind::LeaveStart, 1095.0, false, 2)
            .unwrap();
        let mut by_shift = trial.clone();
        by_shift
            .set_mark(MarkKind::AttackStart, 1096.5, true, 2)
            .unwrap();
        trial
            .set_mark(MarkKind::AttackStart, 1096.5, false, 2)
            .unwrap();
        assert_eq!(by_shift.fight_starts(), trial.fight_starts());
        let reference = Reference {
            id: "r".into(),
            route_id: "red-6".into(),
            name: "n".into(),
            kills: vec![99.0, 118.0],
            fight_starts: vec![Some(79.0), None],
            fight_start_sources: vec![Some(StartSource::Manual), None],
            video_url: None,
            video_anchor: None,
            video_offset: None,
            champion: None,
        };
        let rows = trial_rows(&[Raptors, Red], &trial, Some(&reference));
        assert!(close(rows[0].fight, 20.0));
        assert!(close(rows[0].overlap, 5.0));
        assert!(close(rows[1].hit, 96.5));
        assert_eq!(rows[1].start_source, Some(StartSource::Mark));
        assert_eq!(rows[0].ref_start_source, Some(StartSource::Manual));
        assert_eq!(rows[1].ref_start_source, None);
        assert!(close(rows[1].travel, 0.0));
        assert!(close(rows[1].fight, 20.0));
        assert!(close(rows[1].actual_travel, 1.5));
        assert!(close(rows[0].ref_hit, 79.0));
        assert_eq!(rows[1].ref_hit, None);
    }

    #[test]
    fn kills_before_their_camp_spawned_are_left_out_of_the_table() {
        use crate::model::TrialStatus;
        let trial = Trial {
            id: 1,
            route_id: "blue-6".into(),
            started_at: 1000.0,
            started_at_ms: None,
            kills: vec![1001.3, 1080.0],
            hits: vec![None, Some(1056.0)],
            status: TrialStatus::Aborted,
            marks: Vec::new(),
            recording: None,
            champion: None,
            excluded: false,
        };
        let rows = trial_rows(&[Blue, Gromp], &trial, None);
        assert!(
            rows.iter()
                .all(|r| r.kill.is_none() && r.hit.is_none() && r.start_source.is_none())
        );
        assert!(rows.iter().all(|r| r.segment.is_none()));
    }

    #[test]
    fn reference_has_no_overlap() {
        let own = Times {
            kills: &[78.0],
            hits: &[Some(56.0)],
            leaves: &[Some(77.0)],
        };
        let rows = split_rows(&[Blue], own, Some(kills(&[77.0])));
        assert!(close(rows[0].overlap, 1.0));
        assert!(close(rows[0].total_delta, 1.0));
    }

    fn row(segment_delta: f64, travel_delta: Option<f64>, fight_delta: Option<f64>) -> SplitRow {
        let mut r = split_rows(&[Blue], kills(&[60.0]), None).remove(0);
        r.segment_delta = Some(segment_delta);
        r.travel_delta = travel_delta;
        r.fight_delta = fight_delta;
        r
    }

    #[test]
    fn biggest_loss_names_the_worst_segment_and_its_part() {
        let rows = [
            row(0.8, Some(0.6), Some(0.2)),
            row(2.3, Some(-0.1), Some(2.4)),
            row(-1.0, None, None),
        ];
        let loss = biggest_loss(&rows).unwrap();
        assert_eq!((loss.index, loss.part), (1, LossPart::Fight));
        assert!(close(Some(loss.seconds), 2.4));
        assert!(close(Some(loss.segment_delta), 2.3));
        let loss = biggest_loss(&rows[..1]).unwrap();
        assert_eq!((loss.index, loss.part), (0, LossPart::Travel));
    }

    #[test]
    fn biggest_loss_without_a_split_or_within_noise() {
        let loss = biggest_loss(&[row(1.2, None, Some(1.0))]).unwrap();
        assert_eq!(loss.part, LossPart::Segment);
        assert!(close(Some(loss.seconds), 1.2));
        assert_eq!(biggest_loss(&[row(0.5, Some(0.5), Some(0.0))]), None);
        // No reference: no deltas at all.
        assert_eq!(
            biggest_loss(&split_rows(&[Blue], kills(&[60.0]), None)),
            None
        );
    }

    #[test]
    fn breakdown_sums_travel_and_fight_and_keeps_what_cannot_be_split() {
        let rows = [
            row(0.8, Some(0.6), Some(0.2)),
            row(2.3, Some(-0.1), Some(2.4)),
            row(1.0, None, None),
        ];
        let b = breakdown(&rows).unwrap();
        assert!(close(Some(b.total), 4.1));
        assert!(close(Some(b.travel), 0.5));
        assert!(close(Some(b.fight), 2.6));
        assert!(close(Some(b.unsplit), 1.0));
        // The total is the last cumulative delta.
        let rows = split_rows(
            &[Blue, Gromp],
            kills(&[67.0, 76.0]),
            Some(kills(&[65.6, 74.3])),
        );
        assert!(close(breakdown(&rows).map(|b| b.total), 1.7));
        assert!(close(rows[1].total_delta, 1.7));
        assert_eq!(breakdown(&split_rows(&[Blue], kills(&[60.0]), None)), None);
    }
}
