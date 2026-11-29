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
    fn rejects_bad_clock() {
        for text in ["", "1:75", "-3", "a:10", "1:2:3"] {
            assert!(parse_clock(text).is_err(), "{text}");
        }
    }
}
