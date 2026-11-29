//! Turns a stream of Live Client Data samples into trials and camp kills.
//!
//! A kill shows up as a jump in gold or creep score. Multi-monster camps give
//! several jumps, so jumps closer than `merge_window` form one kill, timed at
//! the last jump. `gameTime` going backwards is a practice-tool reset and
//! closes the trial.

use serde::{Deserialize, Serialize};

use crate::model::{Trial, TrialStatus};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub game_time: f64,
    pub gold: f64,
    pub creep_score: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DetectConfig {
    /// Gold gained between two samples that counts as a kill (passive income stays below it).
    pub min_gold_gain: f64,
    /// Jumps within this many game seconds belong to the same camp.
    pub merge_window: f64,
    /// `gameTime` must drop by more than this to count as a reset.
    pub reset_tolerance: f64,
}

impl Default for DetectConfig {
    fn default() -> Self {
        Self {
            min_gold_gain: 10.0,
            merge_window: 2.0,
            reset_tolerance: 1.0,
        }
    }
}

pub struct Tracker {
    cfg: DetectConfig,
    route_id: String,
    camp_count: usize,
    next_id: u64,
    prev: Option<Sample>,
    current: Option<Trial>,
    /// Game time of the latest jump not yet committed as a kill.
    pending: Option<f64>,
}

impl Tracker {
    pub fn new(cfg: DetectConfig, route_id: String, camp_count: usize, first_id: u64) -> Self {
        Self {
            cfg,
            route_id,
            camp_count,
            next_id: first_id,
            prev: None,
            current: None,
            pending: None,
        }
    }

    pub fn current(&self) -> Option<&Trial> {
        self.current.as_ref()
    }

    /// Feeds one sample. Returns the trial a reset just closed, if any.
    pub fn feed(&mut self, s: Sample) -> Option<Trial> {
        let mut closed = None;
        match self.prev {
            Some(p) if s.game_time < p.game_time - self.cfg.reset_tolerance => {
                closed = self.close();
                self.start(s.game_time);
            }
            Some(p) => {
                let gained =
                    s.gold - p.gold >= self.cfg.min_gold_gain || s.creep_score > p.creep_score;
                if gained && self.accepting() {
                    self.pending = Some(s.game_time);
                }
            }
            None => self.start(s.game_time),
        }
        if let Some(t) = self.pending
            && s.game_time - t > self.cfg.merge_window
        {
            self.push_kill(t);
        }
        self.prev = Some(s);
        closed
    }

    /// The game went away (closed, loading screen). Closes the trial.
    pub fn disconnect(&mut self) -> Option<Trial> {
        self.prev = None;
        self.close()
    }

    /// Switches route. The running trial is closed; the next sample starts a new one.
    pub fn set_route(&mut self, route_id: String, camp_count: usize) -> Option<Trial> {
        let closed = self.close();
        self.route_id = route_id;
        self.camp_count = camp_count;
        self.prev = None;
        closed
    }

    /// Marks the current camp as cleared now, for when automatic detection missed it.
    pub fn manual_split(&mut self) {
        if !self.accepting() {
            return;
        }
        let at = self.pending.or(self.prev.map(|p| p.game_time));
        if let Some(t) = at {
            self.push_kill(t);
        }
    }

    /// Removes the last kill (or the uncommitted jump), for a false detection.
    pub fn undo(&mut self) {
        if self.pending.take().is_some() {
            return;
        }
        if let Some(trial) = self.current.as_mut() {
            trial.kills.pop();
            trial.status = TrialStatus::InProgress;
        }
    }

    fn accepting(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|t| t.kills.len() < self.camp_count)
    }

    fn start(&mut self, game_time: f64) {
        self.pending = None;
        self.current = Some(Trial {
            id: self.next_id,
            route_id: self.route_id.clone(),
            started_at: game_time,
            kills: Vec::new(),
            status: TrialStatus::InProgress,
        });
        self.next_id += 1;
    }

    fn push_kill(&mut self, t: f64) {
        self.pending = None;
        if let Some(trial) = self.current.as_mut() {
            trial.kills.push(t);
            if trial.kills.len() >= self.camp_count {
                trial.status = TrialStatus::Completed;
            }
        }
    }

    /// Ends the current trial. A trial with no kill is dropped.
    fn close(&mut self) -> Option<Trial> {
        if let Some(t) = self.pending
            && self.accepting()
        {
            self.push_kill(t);
        }
        let mut trial = self.current.take()?;
        if trial.kills.is_empty() {
            return None;
        }
        if trial.status == TrialStatus::InProgress {
            trial.status = TrialStatus::Aborted;
        }
        Some(trial)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(game_time: f64, gold: f64, creep_score: u32) -> Sample {
        Sample {
            game_time,
            gold,
            creep_score,
        }
    }

    fn tracker(camps: usize) -> Tracker {
        Tracker::new(DetectConfig::default(), "r".into(), camps, 1)
    }

    /// Feeds samples every 0.25 s from `from` to `to` with constant gold and CS.
    fn idle(t: &mut Tracker, from: f64, to: f64, gold: f64, cs: u32) {
        let mut g = from;
        while g <= to {
            t.feed(s(g, gold, cs));
            g += 0.25;
        }
    }

    #[test]
    fn passive_gold_is_not_a_kill() {
        let mut t = tracker(2);
        let mut gold = 500.0;
        let mut g = 90.0;
        while g < 120.0 {
            t.feed(s(g, gold, 0));
            gold += 0.5;
            g += 0.25;
        }
        assert!(t.current().unwrap().kills.is_empty());
    }

    #[test]
    fn multi_monster_camp_counts_once_at_last_jump() {
        let mut t = tracker(2);
        idle(&mut t, 90.0, 100.0, 500.0, 0);
        t.feed(s(100.25, 555.0, 1)); // big wolf
        t.feed(s(101.0, 567.0, 2)); // small wolf
        t.feed(s(101.5, 579.0, 3)); // small wolf
        idle(&mut t, 101.75, 105.0, 579.0, 3);
        assert_eq!(t.current().unwrap().kills, vec![101.5]);
    }

    #[test]
    fn creep_score_alone_detects_a_kill_with_infinite_gold() {
        let mut t = tracker(1);
        idle(&mut t, 90.0, 95.0, 99_999.0, 0);
        t.feed(s(95.25, 99_999.0, 4));
        idle(&mut t, 95.5, 99.0, 99_999.0, 4);
        let trial = t.current().unwrap();
        assert_eq!(trial.kills, vec![95.25]);
        assert_eq!(trial.status, TrialStatus::Completed);
    }

    #[test]
    fn reset_closes_trial_as_aborted_and_starts_new_one() {
        let mut t = tracker(3);
        idle(&mut t, 90.0, 95.0, 500.0, 0);
        t.feed(s(95.25, 590.0, 4));
        let closed = t.feed(s(0.5, 500.0, 0)).expect("reset closes the trial");
        assert_eq!(
            closed.kills,
            vec![95.25],
            "pending jump is committed on close"
        );
        assert_eq!(closed.status, TrialStatus::Aborted);
        let next = t.current().unwrap();
        assert_ne!(next.id, closed.id);
        assert!(next.kills.is_empty());
        assert_eq!(next.started_at, 0.5);
    }

    #[test]
    fn reset_without_kills_drops_the_trial() {
        let mut t = tracker(3);
        idle(&mut t, 90.0, 95.0, 500.0, 0);
        assert_eq!(t.feed(s(0.0, 500.0, 0)), None);
    }

    #[test]
    fn completed_trial_ignores_later_gains() {
        let mut t = tracker(1);
        idle(&mut t, 90.0, 92.0, 500.0, 0);
        t.feed(s(92.25, 590.0, 4));
        idle(&mut t, 92.5, 96.0, 590.0, 4);
        t.feed(s(96.25, 700.0, 8));
        idle(&mut t, 96.5, 100.0, 700.0, 8);
        let trial = t.current().unwrap();
        assert_eq!(trial.kills, vec![92.25]);
        let closed = t.feed(s(1.0, 500.0, 0)).unwrap();
        assert_eq!(closed.status, TrialStatus::Completed);
    }

    #[test]
    fn manual_split_and_undo() {
        let mut t = tracker(2);
        idle(&mut t, 90.0, 95.0, 500.0, 0);
        t.manual_split();
        assert_eq!(t.current().unwrap().kills, vec![95.0]);
        t.undo();
        assert!(t.current().unwrap().kills.is_empty());
    }

    #[test]
    fn manual_split_uses_pending_jump_time() {
        let mut t = tracker(2);
        idle(&mut t, 90.0, 95.0, 500.0, 0);
        t.feed(s(95.25, 590.0, 4));
        t.feed(s(95.5, 590.0, 4));
        t.manual_split();
        assert_eq!(t.current().unwrap().kills, vec![95.25]);
    }

    #[test]
    fn disconnect_closes_and_reconnect_starts_fresh() {
        let mut t = tracker(2);
        idle(&mut t, 90.0, 92.0, 500.0, 0);
        t.feed(s(92.25, 590.0, 4));
        idle(&mut t, 92.5, 95.0, 590.0, 4);
        let closed = t.disconnect().unwrap();
        assert_eq!(closed.status, TrialStatus::Aborted);
        assert!(t.current().is_none());
        t.feed(s(10.0, 500.0, 0));
        assert!(t.current().unwrap().kills.is_empty());
    }
}
