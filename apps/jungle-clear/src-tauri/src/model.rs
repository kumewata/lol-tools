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

impl Route {
    /// Seconds from a trial's start until each camp first spawns.
    pub fn spawns(&self) -> Vec<f64> {
        self.camps.iter().map(|c| c.first_spawn()).collect()
    }
}

/// Reference ("お手本") times for one route, in in-game clock seconds
/// (the clock a practice-tool reset sets back to 0:00).
/// `kills[i]` is when `route.camps[i]` died.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reference {
    pub id: String,
    pub route_id: String,
    pub name: String,
    pub kills: Vec<f64>,
    /// `fight_starts[i]` is when the fight at `route.camps[i]` began, `None`
    /// where it is unknown. References saved before this field have it empty.
    #[serde(default)]
    pub fight_starts: Vec<Option<f64>>,
    /// `fight_start_sources[i]` is where `fight_starts[i]` came from. References
    /// saved before this field have it empty: the source is unknown.
    #[serde(default)]
    pub fight_start_sources: Vec<Option<StartSource>>,
    /// The reference's YouTube video, stored as
    /// `https://www.youtube.com/watch?v=<id>` (see `youtube_video_id`).
    /// References saved before this field have none.
    #[serde(default)]
    pub video_url: Option<String>,
    /// The video second where the reference's anchor (`anchor_time`) is shown:
    /// in-game time `t` is at `t - anchor_time + video_anchor` in the video.
    /// It is kept as typed so that editing the fight starts never shifts the
    /// video. Set whenever `video_url` is.
    #[serde(default)]
    pub video_anchor: Option<f64>,
    /// The video second at in-game 0:00, as references saved before
    /// `video_anchor` held it. `Store::load` turns it into `video_anchor`.
    #[serde(default, skip_serializing)]
    pub video_offset: Option<f64>,
    /// The champion played, as `Trial::champion`. Optional: typed in, or
    /// taken from the trial a reference was made from.
    #[serde(default)]
    pub champion: Option<String>,
}

impl Reference {
    /// The in-game time `video_anchor` shows: the first camp's fight start, or
    /// without one the spawn of `first_camp` (the route's first camp).
    pub fn anchor_time(&self, first_camp: Option<Camp>) -> f64 {
        self.fight_starts
            .first()
            .copied()
            .flatten()
            .unwrap_or_else(|| first_camp.map_or(55.0, Camp::first_spawn))
    }
}

/// Where a fight start came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartSource {
    /// An attack-start mark set on the recording.
    Mark,
    /// The first hit taken, about 0.7 s after the first attack.
    Hit,
    /// Typed in with the reference times.
    Manual,
}

/// The sources of typed-in fight starts.
pub fn manual_sources(starts: &[Option<f64>]) -> Vec<Option<StartSource>> {
    starts
        .iter()
        .map(|s| s.map(|_| StartSource::Manual))
        .collect()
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
    /// Wall-clock time the trial started, milliseconds since the Unix epoch
    /// (UTC). Trials saved before this field have `None`: their time is unknown.
    #[serde(default)]
    pub started_at_ms: Option<u64>,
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
    /// Id of the recording (a folder under `<Videos>/Jungle Lap`) being
    /// made when the trial started. Trials saved before this app recorded
    /// may hold a LoL Guide id, which no longer resolves.
    #[serde(default)]
    pub recording: Option<String>,
    /// The champion played, as Data Dragon's id ("Talon", "MonkeyKing"), read
    /// from the Live Client Data API when the trial started. `None` when the
    /// API did not give it.
    #[serde(default)]
    pub champion: Option<String>,
    /// Left out of the stats and the trend by hand (a misdetected or botched
    /// run). It stays in the history and keeps its table. Trials saved
    /// before this field are counted.
    #[serde(default)]
    pub excluded: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkKind {
    /// First attack on a camp, set by hand on the recording.
    AttackStart,
    /// Started walking away from a camp toward the next one: the last attack
    /// on it, at or before its kill. It belongs to the camp it is set on.
    LeaveStart,
}

/// `game_time` is raw `gameTime`, like `Trial::kills`. `camp` is the index of
/// the route camp the mark belongs to. Marks saved before this field have
/// `None` and belong to the camp whose segment holds `game_time`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub kind: MarkKind,
    pub game_time: f64,
    #[serde(default)]
    pub camp: Option<usize>,
}

impl Trial {
    /// Segment `t` falls in: segment `i` ends at `kills[i]`, and
    /// `kills.len()` is the time after the last kill.
    fn segment_of(&self, t: f64) -> usize {
        self.kills.partition_point(|&k| k < t)
    }

    /// The camp `mark` belongs to.
    fn camp_of(&self, mark: &Mark) -> usize {
        mark.camp.unwrap_or_else(|| self.segment_of(mark.game_time))
    }

    /// Sets a mark of `kind` at `game_time` on a route of `camps` camps,
    /// replacing the same kind on the same camp, and returns the camp's index.
    /// The mark goes to the camp whose segment holds `game_time`, or to the
    /// next camp when `next` is set. An attack start also goes to the next
    /// camp when this camp already has an earlier one: the next camp was
    /// started before this one died.
    pub fn set_mark(
        &mut self,
        kind: MarkKind,
        game_time: f64,
        next: bool,
        camps: usize,
    ) -> Result<usize, String> {
        let seg = self.segment_of(game_time);
        let started_before =
            kind == MarkKind::AttackStart && self.mark(kind, seg).is_some_and(|t| t < game_time);
        let camp = if next || (started_before && seg + 1 < camps) {
            seg + 1
        } else {
            seg
        };
        if camp >= camps {
            return Err("最後のキャンプの次はありません".into());
        }
        let marks = std::mem::take(&mut self.marks);
        self.marks = marks
            .into_iter()
            .filter(|m| m.kind != kind || self.camp_of(m) != camp)
            .collect();
        self.marks.push(Mark {
            kind,
            game_time,
            camp: Some(camp),
        });
        Ok(camp)
    }

    /// The mark of `kind` on camp `i` (the one killed at `kills[i]`).
    pub fn mark(&self, kind: MarkKind, i: usize) -> Option<f64> {
        self.marks
            .iter()
            .find(|m| m.kind == kind && self.camp_of(m) == i)
            .map(|m| m.game_time)
    }

    /// When the fight at each killed camp began: the attack-start mark if one
    /// was set, else the detected hit. Raw `gameTime`, one per kill.
    pub fn fight_starts(&self) -> Vec<Option<f64>> {
        self.sourced_fight_starts()
            .into_iter()
            .map(|s| s.map(|(t, _)| t))
            .collect()
    }

    /// `fight_starts` with where each came from.
    pub fn sourced_fight_starts(&self) -> Vec<Option<(f64, StartSource)>> {
        (0..self.kills.len())
            .map(|i| {
                let hit = self.hits.get(i).copied().flatten();
                self.mark(MarkKind::AttackStart, i)
                    .map(|t| (t, StartSource::Mark))
                    .or(hit.map(|t| (t, StartSource::Hit)))
            })
            .collect()
    }

    /// When the champion started leaving each killed camp: its leave-start
    /// mark, `None` without one. Raw `gameTime`, one per kill.
    pub fn leave_starts(&self) -> Vec<Option<f64>> {
        (0..self.kills.len())
            .map(|i| self.mark(MarkKind::LeaveStart, i))
            .collect()
    }

    /// How many kills, from the first, came after their camp of `camps`
    /// spawned. Trials recorded before the tracker checked this may hold a
    /// kill before its camp was up (shop gold read as a kill); that kill and
    /// every later one are not real, since each later kill belongs to the
    /// camp before the one it is filed under.
    pub fn spawned_kills(&self, camps: &[Camp]) -> usize {
        self.kills
            .iter()
            .zip(camps)
            .take_while(|&(&k, c)| k - self.started_at >= c.first_spawn())
            .count()
    }

    /// Whether the trial can be filed under a route of `camps` camps. Kills,
    /// hits and marks are kept by camp index, so moving keeps their order and
    /// only renames the camps. Nothing may fall off the end, and a completed
    /// trial needs the same number of camps so that it stays completed.
    pub fn fits_route(&self, camps: usize) -> Result<(), String> {
        let kills = self.kills.len();
        if self.status == TrialStatus::Completed && kills != camps {
            return Err(format!(
                "完走した試行は、キャンプ数が同じ（{kills}）ルートにだけ付け替えられます"
            ));
        }
        if kills > camps {
            return Err(format!(
                "撃破が {kills} 件あるので、キャンプが {camps} のルートには付け替えられません"
            ));
        }
        if self.marks.iter().any(|m| self.camp_of(m) >= camps) {
            return Err("印を付けたキャンプが新しいルートにないので付け替えられません".into());
        }
        Ok(())
    }

    /// A reference with this trial's kills and fight starts on the in-game
    /// clock. `None` unless the trial finished its route.
    pub fn to_reference(&self, id: String, name: String) -> Option<Reference> {
        if self.status != TrialStatus::Completed {
            return None;
        }
        let since_start = |t: f64| t - self.started_at;
        let starts = self.sourced_fight_starts();
        Some(Reference {
            id,
            route_id: self.route_id.clone(),
            name,
            kills: self.kills.iter().copied().map(since_start).collect(),
            fight_starts: starts
                .iter()
                .map(|s| s.map(|(t, _)| since_start(t)))
                .collect(),
            fight_start_sources: starts.iter().map(|s| s.map(|(_, src)| src)).collect(),
            video_url: None,
            video_anchor: None,
            video_offset: None,
            champion: self.champion.clone(),
        })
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

/// A typed-in champion: trimmed, blank is none.
pub fn parse_champion(text: &str) -> Option<String> {
    match text.trim() {
        "" => None,
        name => Some(name.to_string()),
    }
}

/// Parses "1:42.3", "01:42", or "102.3" into seconds.
pub fn parse_clock(text: &str) -> Result<f64, String> {
    let text = text.trim();
    // The value as typed, in 「」 (not Rust's debug quotes), as DESIGN.md「エラー」.
    let bad = || format!("「{text}」は時刻として読めません（例: 1:42.3）");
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

/// Parses typed-in reference times, one kill and one optional fight start
/// (blank when unknown) per camp, checking they are in order.
pub fn parse_reference_times(
    kills: &[String],
    starts: &[String],
) -> Result<(Vec<f64>, Vec<Option<f64>>), String> {
    if starts.len() != kills.len() {
        return Err("キャンプの数だけ時刻を入れてください".into());
    }
    // Errors name the field: which camp (in the form's order) and which time.
    let at = |i: usize, what: &'static str| {
        move |e: String| format!("{} つ目のキャンプの{what}: {e}", i + 1)
    };
    let kills = kills
        .iter()
        .enumerate()
        .map(|(i, t)| parse_clock(t).map_err(at(i, "撃破")))
        .collect::<Result<Vec<_>, _>>()?;
    if kills.windows(2).any(|w| w[1] <= w[0]) {
        return Err("撃破時刻はキャンプの順に増えていく必要があります".into());
    }
    let starts = starts
        .iter()
        .enumerate()
        .map(|(i, t)| match t.trim() {
            "" => Ok(None),
            t => parse_clock(t).map(Some).map_err(at(i, "殴り始め")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    if starts
        .iter()
        .zip(&kills)
        .any(|(s, &k)| s.is_some_and(|s| s > k))
    {
        return Err("殴り始めは、そのキャンプの撃破より前にしてください".into());
    }
    Ok((kills, starts))
}

/// Hosts a reference video may be on, each with the paths that carry the id.
const YOUTUBE_HOSTS: &[(&str, &[&str])] = &[
    ("youtube.com", &["watch", "embed/", "shorts/", "live/"]),
    ("www.youtube.com", &["watch", "embed/", "shorts/", "live/"]),
    ("m.youtube.com", &["watch", "embed/", "shorts/", "live/"]),
    ("youtu.be", &[""]),
    ("youtube-nocookie.com", &["embed/"]),
    ("www.youtube-nocookie.com", &["embed/"]),
];

fn is_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The video id (11 characters) of a YouTube URL: `youtube.com/watch?v=<id>`,
/// `youtu.be/<id>`, `youtube.com/{embed,shorts,live}/<id>` or
/// `youtube-nocookie.com/embed/<id>`, with or without `https://`. Any other
/// host, a user or port in the URL, or a malformed id is an error.
pub fn youtube_video_id(url: &str) -> Result<String, String> {
    let url = url.trim();
    let bad = || {
        format!(
            "「{url}」は YouTube の動画の URL として読めません（例: https://www.youtube.com/watch?v=xxxxxxxxxxx）"
        )
    };
    let scheme = url.find("://").map_or(0, |i| i + 3);
    let rest = match url[..scheme].to_ascii_lowercase().as_str() {
        "" | "https://" | "http://" => &url[scheme..],
        _ => return Err(bad()),
    };
    let (host, rest) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let host = host.to_ascii_lowercase();
    let paths = YOUTUBE_HOSTS
        .iter()
        .find(|(h, _)| *h == host)
        .map(|(_, p)| *p)
        .ok_or_else(bad)?;
    let rest = rest.split('#').next().unwrap_or_default();
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let id = if path == "watch" && paths.contains(&"watch") {
        query
            .split('&')
            .find_map(|kv| kv.strip_prefix("v="))
            .ok_or_else(bad)?
    } else {
        paths
            .iter()
            .filter(|p| **p != "watch")
            .find_map(|p| path.strip_prefix(p))
            .map(|id| id.trim_end_matches('/'))
            .ok_or_else(bad)?
    };
    if is_video_id(id) {
        Ok(id.to_string())
    } else {
        Err(bad())
    }
}

/// The URL a reference stores for video `id`.
pub fn youtube_url(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

/// The URL that opens video `id` at `seconds` in a browser; before 0 is 0.
pub fn youtube_url_at(id: &str, seconds: f64) -> String {
    let at = if seconds.is_finite() && seconds > 0.0 {
        seconds.floor() as u64
    } else {
        0
    };
    format!("{}&t={at}s", youtube_url(id))
}

/// Parses a video time: "1:02:03", "62:03", "95.5", or any of these after a
/// "-" (the video starts after the trial's 0:00).
pub fn parse_video_time(text: &str) -> Result<f64, String> {
    let text = text.trim();
    let bad = || format!("「{text}」は動画の時刻として読めません（例: 1:02:03、3:15、-0:05）");
    let (sign, body) = match text.strip_prefix('-') {
        Some(body) => (-1.0, body.trim()),
        None => (1.0, text),
    };
    let seconds = match body.split_once(':') {
        Some((h, ms)) if ms.contains(':') => {
            let h: u32 = h.parse().map_err(|_| bad())?;
            let (m, s) = ms.split_once(':').ok_or_else(bad)?;
            let m: u32 = m.parse().map_err(|_| bad())?;
            if m >= 60 {
                return Err(bad());
            }
            let s = parse_clock(&format!("0:{s}")).map_err(|_| bad())?;
            f64::from(h) * 3600.0 + f64::from(m) * 60.0 + s
        }
        _ => parse_clock(body).map_err(|_| bad())?,
    };
    Ok(sign * seconds)
}

/// Parses a reference's video fields: a blank URL is no video, and a URL
/// needs the video time of its anchor. Returns the stored URL and that time.
pub fn parse_reference_video(
    url: &str,
    anchor: &str,
) -> Result<(Option<String>, Option<f64>), String> {
    if url.trim().is_empty() {
        return Ok((None, None));
    }
    let id = youtube_video_id(url)?;
    if anchor.trim().is_empty() {
        return Err("最初のキャンプを殴り始めた場面が動画の何秒かを入れてください".into());
    }
    Ok((Some(youtube_url(&id)), Some(parse_video_time(anchor)?)))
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
            started_at_ms: None,
            kills: vec![80.0, 100.0],
            hits: vec![Some(56.0), Some(82.0)],
            status: TrialStatus::Completed,
            marks: Vec::new(),
            recording: None,
            champion: None,
            excluded: false,
        };
        let mut set = |kind, t| trial.set_mark(kind, t, false, 2);
        assert_eq!(set(MarkKind::AttackStart, 55.5), Ok(0));
        assert_eq!(set(MarkKind::AttackStart, 55.0), Ok(0));
        assert_eq!(set(MarkKind::LeaveStart, 81.0), Ok(1));
        assert_eq!(set(MarkKind::AttackStart, 99.0), Ok(1));
        assert_eq!(set(MarkKind::AttackStart, 98.5), Ok(1));
        assert_eq!(
            trial.marks,
            [
                Mark {
                    kind: MarkKind::AttackStart,
                    game_time: 55.0,
                    camp: Some(0),
                },
                Mark {
                    kind: MarkKind::LeaveStart,
                    game_time: 81.0,
                    camp: Some(1),
                },
                Mark {
                    kind: MarkKind::AttackStart,
                    game_time: 98.5,
                    camp: Some(1),
                },
            ]
        );
        assert_eq!(trial.mark(MarkKind::LeaveStart, 1), Some(81.0));
        assert_eq!(trial.fight_starts(), [Some(55.0), Some(98.5)]);
    }

    fn three_camps() -> Trial {
        Trial {
            id: 1,
            route_id: "red-6".into(),
            started_at: 0.0,
            started_at_ms: None,
            kills: vec![80.0, 100.0, 120.0],
            hits: vec![None; 3],
            status: TrialStatus::Completed,
            marks: Vec::new(),
            recording: None,
            champion: None,
            excluded: false,
        }
    }

    #[test]
    fn next_camp_attack_start_before_the_previous_kill() {
        let mut trial = three_camps();
        // Shift+A: the next camp, even with nothing on this one.
        assert_eq!(trial.set_mark(MarkKind::AttackStart, 77.0, true, 3), Ok(1));
        assert_eq!(trial.fight_starts(), [None, Some(77.0), None]);
        // There is no camp after the last.
        assert!(
            trial
                .set_mark(MarkKind::AttackStart, 110.0, true, 3)
                .is_err()
        );
        assert!(
            trial
                .set_mark(MarkKind::LeaveStart, 130.0, false, 3)
                .is_err()
        );
        assert_eq!(trial.marks.len(), 1);
    }

    #[test]
    fn second_attack_start_in_a_segment_goes_to_the_next_camp() {
        let mut trial = three_camps();
        assert_eq!(trial.set_mark(MarkKind::AttackStart, 56.0, false, 3), Ok(0));
        assert_eq!(trial.set_mark(MarkKind::AttackStart, 76.5, false, 3), Ok(1));
        // A third in the same segment re-marks the next camp.
        assert_eq!(trial.set_mark(MarkKind::AttackStart, 77.0, false, 3), Ok(1));
        // In the last camp's segment there is no next camp: it replaces.
        assert_eq!(
            trial.set_mark(MarkKind::AttackStart, 101.0, false, 3),
            Ok(2)
        );
        assert_eq!(
            trial.set_mark(MarkKind::AttackStart, 103.0, false, 3),
            Ok(2)
        );
        assert_eq!(trial.fight_starts(), [Some(56.0), Some(77.0), Some(103.0)]);
        // Leave starts are never moved on.
        assert_eq!(trial.set_mark(MarkKind::LeaveStart, 78.0, false, 3), Ok(0));
        assert_eq!(trial.set_mark(MarkKind::LeaveStart, 79.0, false, 3), Ok(0));
    }

    #[test]
    fn marks_saved_without_a_camp_belong_to_their_segment() {
        let mut trial = three_camps();
        trial.marks = serde_json::from_str(
            r#"[{"kind":"attack_start","game_time":56.0},{"kind":"attack_start","game_time":85.0}]"#,
        )
        .unwrap();
        assert_eq!(trial.fight_starts(), [Some(56.0), Some(85.0), None]);
        assert_eq!(trial.set_mark(MarkKind::AttackStart, 84.0, false, 3), Ok(1));
        assert_eq!(trial.fight_starts(), [Some(56.0), Some(84.0), None]);
    }

    #[test]
    fn completed_trial_becomes_a_reference_on_the_in_game_clock() {
        let mut trial = Trial {
            id: 1,
            route_id: "blue-6".into(),
            started_at: 1000.0,
            started_at_ms: None,
            kills: vec![1080.0, 1100.0],
            hits: vec![Some(1056.0), None],
            status: TrialStatus::Aborted,
            marks: vec![Mark {
                kind: MarkKind::AttackStart,
                game_time: 1055.0,
                camp: None,
            }],
            recording: None,
            champion: None,
            excluded: false,
        };
        assert_eq!(trial.to_reference("r".into(), "n".into()), None);
        trial.status = TrialStatus::Completed;
        trial.champion = Some("Talon".into());
        let reference = trial.to_reference("r".into(), "n".into()).unwrap();
        assert_eq!(reference.route_id, "blue-6");
        assert_eq!(reference.champion.as_deref(), Some("Talon"));
        assert_eq!(reference.kills, [80.0, 100.0]);
        assert_eq!(reference.fight_starts, [Some(55.0), None]);
        assert_eq!(
            reference.fight_start_sources,
            [Some(StartSource::Mark), None]
        );
        trial.marks.clear();
        let reference = trial.to_reference("r".into(), "n".into()).unwrap();
        assert_eq!(reference.fight_starts, [Some(56.0), None]);
        assert_eq!(
            reference.fight_start_sources,
            [Some(StartSource::Hit), None]
        );
    }

    #[test]
    fn kills_before_their_camp_spawned_end_the_real_ones() {
        let mut trial = three_camps();
        trial.started_at = 1000.0;
        trial.kills = vec![1080.0, 1100.0, 1120.0];
        let camps = [Camp::Blue, Camp::Gromp, Camp::Wolves];
        assert_eq!(trial.spawned_kills(&camps), 3);
        // Blue "killed" 1.3 s in: nothing after it counts either.
        trial.kills = vec![1001.3, 1080.0, 1100.0];
        assert_eq!(trial.spawned_kills(&camps), 0);
        // Gromp first spawns at 1:07, so a kill at 1:00 is too early.
        trial.kills = vec![1060.0];
        assert_eq!(trial.spawned_kills(&[Camp::Gromp]), 0);
        assert_eq!(trial.spawned_kills(&[Camp::Blue]), 1);
    }

    #[test]
    fn reference_without_fight_starts_still_loads() {
        let reference: Reference = serde_json::from_str(
            r#"{"id":"ref-1","route_id":"red-6","name":"お手本","kills":[80.0,95.5]}"#,
        )
        .unwrap();
        assert_eq!(reference.kills, [80.0, 95.5]);
        assert!(reference.fight_starts.is_empty());
        assert!(reference.fight_start_sources.is_empty());
        assert_eq!(reference.video_url, None);
        assert_eq!(reference.video_anchor, None);
    }

    #[test]
    fn takes_the_id_from_youtube_urls() {
        for url in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=95s",
            "https://www.youtube.com/watch?feature=share&v=dQw4w9WgXcQ#x",
            " youtube.com/watch?v=dQw4w9WgXcQ ",
            "http://m.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ?si=abc&t=12",
            "https://www.youtube.com/embed/dQw4w9WgXcQ?start=3",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ",
            "https://www.youtube.com/live/dQw4w9WgXcQ?si=x",
            "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ",
            "HTTPS://WWW.YOUTUBE.COM/watch?v=dQw4w9WgXcQ",
        ] {
            assert_eq!(youtube_video_id(url).as_deref(), Ok("dQw4w9WgXcQ"), "{url}");
        }
    }

    #[test]
    fn rejects_urls_that_are_not_a_youtube_video() {
        for url in [
            "",
            "https://example.com/watch?v=dQw4w9WgXcQ",
            "https://youtube.com.evil.com/watch?v=dQw4w9WgXcQ",
            "https://evil.com/youtube.com/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com@evil.com/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com:8080/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com/watch?v=short",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ1",
            "https://www.youtube.com/watch?v=dQw4w9WgX%22",
            "https://www.youtube.com/watch",
            "https://www.youtube.com/channel/UCabcdefghij",
            "https://youtu.be/",
            "https://www.youtube-nocookie.com/watch?v=dQw4w9WgXcQ",
            "javascript:alert(1)//youtu.be/dQw4w9WgXcQ",
        ] {
            assert!(youtube_video_id(url).is_err(), "{url}");
        }
    }

    #[test]
    fn browser_url_starts_at_a_whole_second_not_before_zero() {
        let at = |s| youtube_url_at("dQw4w9WgXcQ", s);
        assert_eq!(
            at(95.7),
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=95s"
        );
        assert_eq!(at(-3.0), "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=0s");
        assert_eq!(
            at(f64::NAN),
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=0s"
        );
    }

    #[test]
    fn parses_video_times() {
        assert_eq!(parse_video_time("1:02:03"), Ok(3723.0));
        assert_eq!(parse_video_time("62:03.5"), Ok(3723.5));
        assert_eq!(parse_video_time("95"), Ok(95.0));
        assert_eq!(parse_video_time("-0:05"), Ok(-5.0));
        for text in ["", "1:60:00", "1:00:60", "a", "--1", "1:2:3:4"] {
            assert!(parse_video_time(text).is_err(), "{text}");
        }
    }

    #[test]
    fn reference_video_needs_its_anchor() {
        assert_eq!(parse_reference_video(" ", "1:00"), Ok((None, None)));
        assert_eq!(
            parse_reference_video("https://youtu.be/dQw4w9WgXcQ?t=40", "2:05"),
            Ok((
                Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ".into()),
                Some(125.0)
            ))
        );
        assert!(parse_reference_video("https://youtu.be/dQw4w9WgXcQ", "").is_err());
        assert!(parse_reference_video("https://vimeo.com/1", "1:00").is_err());
    }

    #[test]
    fn reference_times_take_optional_fight_starts() {
        let strings = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            parse_reference_times(&strings(&["1:20", "1:40.5"]), &strings(&["0:56", " "])),
            Ok((vec![80.0, 100.5], vec![Some(56.0), None]))
        );
        assert!(parse_reference_times(&strings(&["1:20"]), &strings(&["1:21"])).is_err());
        assert!(parse_reference_times(&strings(&["1:20", "1:10"]), &strings(&["", ""])).is_err());
        assert!(parse_reference_times(&strings(&["1:20"]), &strings(&[])).is_err());
        assert!(parse_reference_times(&strings(&["1:20"]), &strings(&["x"])).is_err());
    }

    #[test]
    fn reference_time_errors_name_the_field_and_quote_the_value() {
        let strings = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            parse_reference_times(
                &strings(&["1:20", "1:40", "1:6x.2"]),
                &strings(&["", "", ""])
            ),
            Err("3 つ目のキャンプの撃破: 「1:6x.2」は時刻として読めません（例: 1:42.3）".into())
        );
        assert_eq!(
            parse_reference_times(&strings(&["1:20"]), &strings(&["x"])),
            Err("1 つ目のキャンプの殴り始め: 「x」は時刻として読めません（例: 1:42.3）".into())
        );
    }

    #[test]
    fn rejects_bad_clock() {
        for text in ["", "1:75", "-3", "a:10", "1:2:3"] {
            assert!(parse_clock(text).is_err(), "{text}");
        }
    }
}
