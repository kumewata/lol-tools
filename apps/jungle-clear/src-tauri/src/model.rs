use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Camp {
    Blue,
    Gromp,
    Wolves,
    Raptors,
    Red,
    Krugs,
    Scuttle,
}

impl Camp {
    /// Seconds from the start of a game (or a practice-tool reset) until the
    /// camp first spawns: 0:55, gromp 1:07, per the owner on the current patch.
    /// The scuttle crab's time is unverified and uses the same 0:55.
    pub fn first_spawn(self) -> f64 {
        match self {
            Camp::Gromp => 67.0,
            _ => 55.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Route {
    pub id: String,
    pub name: String,
    pub camps: Vec<Camp>,
    #[serde(default)]
    pub builtin: bool,
}

/// Reference ("お手本") kill times for one route, in in-game clock seconds
/// (the clock a practice-tool reset sets back to 0:00).
/// `kills[i]` is when `route.camps[i]` died.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reference {
    pub id: String,
    pub route_id: String,
    pub name: String,
    pub kills: Vec<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrialStatus {
    InProgress,
    Completed,
    Aborted,
}

/// One attempt between two practice-tool resets.
/// `started_at`, `kills[i]` and `hits[i]` are raw `gameTime` values: a reset
/// restarts the in-game clock but not `gameTime`, so the in-game time of a kill
/// is `kills[i] - started_at`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trial {
    pub id: u64,
    pub route_id: String,
    pub started_at: f64,
    pub kills: Vec<f64>,
    /// `hits[i]` is when the champion started taking damage at `kills[i]`'s
    /// camp (the stand-in for the first attack), `None` when health was not
    /// read or did not drop. Trials saved before this field have it empty.
    #[serde(default)]
    pub hits: Vec<Option<f64>>,
    pub status: TrialStatus,
    /// Marks set while reviewing the recording, in the order they were set.
    #[serde(default)]
    pub marks: Vec<Mark>,
    /// Id of the recording (a LoL Guide folder name) matched to the trial.
    #[serde(default)]
    pub recording: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkKind {
    /// First attack on a camp, set by hand on the recording.
    AttackStart,
    /// Started walking away from the previous camp.
    LeaveStart,
}

/// `game_time` is raw `gameTime`, like `Trial::kills`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub kind: MarkKind,
    pub game_time: f64,
}

impl Trial {
    /// Segment `t` falls in: segment `i` ends at `kills[i]`, and
    /// `kills.len()` is the time after the last kill.
    fn segment_of(&self, t: f64) -> usize {
        self.kills.partition_point(|&k| k < t)
    }

    /// Sets a mark, replacing the same kind in the same segment.
    pub fn set_mark(&mut self, mark: Mark) {
        let seg = self.segment_of(mark.game_time);
        let marks = std::mem::take(&mut self.marks);
        self.marks = marks
            .into_iter()
            .filter(|m| m.kind != mark.kind || self.segment_of(m.game_time) != seg)
            .collect();
        self.marks.push(mark);
    }

    /// The mark of `kind` in segment `i` (the one ending at `kills[i]`).
    pub fn mark(&self, kind: MarkKind, i: usize) -> Option<f64> {
        self.marks
            .iter()
            .find(|m| m.kind == kind && self.segment_of(m.game_time) == i)
            .map(|m| m.game_time)
    }

    /// When the fight at each killed camp began: the attack-start mark if one
    /// was set, else the detected hit. Raw `gameTime`, one per kill.
    pub fn fight_starts(&self) -> Vec<Option<f64>> {
        (0..self.kills.len())
            .map(|i| {
                self.mark(MarkKind::AttackStart, i)
                    .or(self.hits.get(i).copied().flatten())
            })
            .collect()
    }
}

pub fn builtin_routes() -> Vec<Route> {
    use Camp::*;
    vec![
        Route {
            id: "red-6".into(),
            name: "赤始動 6 キャンプ".into(),
            camps: vec![Red, Krugs, Raptors, Wolves, Blue, Gromp],
            builtin: true,
        },
        Route {
            id: "blue-6".into(),
            name: "青始動 6 キャンプ".into(),
            camps: vec![Blue, Gromp, Wolves, Raptors, Red, Krugs],
            builtin: true,
        },
    ]
}

/// Parses "1:42.3", "01:42", or "102.3" into seconds.
pub fn parse_clock(text: &str) -> Result<f64, String> {
    let text = text.trim();
    let bad = || format!("時刻として読めません: {text:?}（例: 1:42.3）");
    let seconds = match text.split_once(':') {
        Some((m, s)) => {
            let m: u32 = m.parse().map_err(|_| bad())?;
            let s: f64 = s.parse().map_err(|_| bad())?;
            if !(0.0..60.0).contains(&s) {
                return Err(bad());
            }
            f64::from(m) * 60.0 + s
        }
        None => text.parse().map_err(|_| bad())?,
    };
    if seconds.is_finite() && seconds >= 0.0 {
        Ok(seconds)
    } else {
        Err(bad())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_clock_formats() {
        assert_eq!(parse_clock("1:42.3"), Ok(102.3));
        assert_eq!(parse_clock(" 01:42 "), Ok(102.0));
        assert_eq!(parse_clock("95.5"), Ok(95.5));
    }

    #[test]
    fn marks_replace_within_a_segment_and_override_hits() {
        let mut trial = Trial {
            id: 1,
            route_id: "blue-6".into(),
            started_at: 0.0,
            kills: vec![80.0, 100.0],
            hits: vec![Some(56.0), Some(82.0)],
            status: TrialStatus::Completed,
            marks: Vec::new(),
            recording: None,
        };
        let mark = |kind, game_time| Mark { kind, game_time };
        trial.set_mark(mark(MarkKind::AttackStart, 55.0));
        trial.set_mark(mark(MarkKind::AttackStart, 55.5));
        trial.set_mark(mark(MarkKind::LeaveStart, 81.0));
        trial.set_mark(mark(MarkKind::AttackStart, 100.5));
        assert_eq!(
            trial.marks,
            [
                mark(MarkKind::AttackStart, 55.5),
                mark(MarkKind::LeaveStart, 81.0),
                mark(MarkKind::AttackStart, 100.5),
            ]
        );
        assert_eq!(trial.mark(MarkKind::LeaveStart, 1), Some(81.0));
        assert_eq!(trial.fight_starts(), [Some(55.5), Some(82.0)]);
    }

    #[test]
    fn rejects_bad_clock() {
        for text in ["", "1:75", "-3", "a:10", "1:2:3"] {
            assert!(parse_clock(text).is_err(), "{text}");
        }
    }
}
