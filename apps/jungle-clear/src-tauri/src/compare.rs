use serde::Serialize;

use crate::model::Camp;

/// One line of the split table.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SplitRow {
    pub camp: Camp,
    /// In-game time of the kill: seconds since the trial began.
    pub kill: Option<f64>,
    /// Time since the previous kill (or since the first camp spawned).
    pub segment: Option<f64>,
    pub ref_kill: Option<f64>,
    pub ref_segment: Option<f64>,
    /// `segment - ref_segment`, which equals how much `total_delta` grew over
    /// this segment: positive means the gap to the reference widened.
    pub segment_delta: Option<f64>,
    /// `kill - ref_kill`: positive means behind overall.
    pub total_delta: Option<f64>,
}

/// `kills` and `reference` are in-game times (seconds since the game or the
/// last reset). The first segment runs from the first camp's spawn.
pub fn split_rows(camps: &[Camp], kills: &[f64], reference: Option<&[f64]>) -> Vec<SplitRow> {
    let clear_start = camps.first().map_or(0.0, |c| c.first_spawn());
    let segments = |times: &[f64]| -> Vec<f64> {
        times
            .iter()
            .enumerate()
            .map(|(i, &t)| t - if i == 0 { clear_start } else { times[i - 1] })
            .collect()
    };
    let own = segments(kills);
    let reference = reference.unwrap_or(&[]);
    let refs = segments(reference);
    camps
        .iter()
        .enumerate()
        .map(|(i, &camp)| {
            let kill = kills.get(i).copied();
            let ref_kill = reference.get(i).copied();
            let segment = own.get(i).copied();
            let ref_segment = refs.get(i).copied();
            SplitRow {
                camp,
                kill,
                segment,
                ref_kill,
                ref_segment,
                segment_delta: segment.zip(ref_segment).map(|(a, b)| a - b),
                total_delta: kill.zip(ref_kill).map(|(a, b)| a - b),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Camp::*;

    fn close(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-9)
    }

    #[test]
    fn segments_and_deltas() {
        let rows = split_rows(
            &[Blue, Gromp, Wolves],
            &[67.0, 76.0],
            Some(&[65.6, 74.3, 85.0]),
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
            &[60.0, 75.5, 90.0],
            Some(&[61.0, 74.0, 91.5]),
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
        let rows = split_rows(&[Gromp, Blue], &[80.0, 100.0], None);
        assert!(close(rows[0].segment, 13.0));
        assert!(close(rows[1].segment, 20.0));
    }

    #[test]
    fn no_reference() {
        let rows = split_rows(&[Blue], &[65.0], None);
        assert!(close(rows[0].segment, 10.0));
        assert_eq!(rows[0].segment_delta, None);
    }
}
