//! Turns a stream of Live Client Data samples into trials and camp kills.
//!
//! A kill shows up as gold jumps above passive income. A camp with several
//! monsters gives several jumps, seconds apart, so jumps are gathered into one
//! cluster and the cluster becomes a kill, timed at its last jump, once
//! - no jump came for `merge_window` and the cluster holds `camp_gold`, or
//! - no jump came for `max_camp_gap`, whatever it holds.
//!
//! Creep score is not used for kills: in the practice tool it moves in steps of
//! 10 and only for some camps.
//!
//! A trial ends on a practice-tool reset or a new game. A reset does not move
//! `gameTime` back; it puts level to 1, CS to 0, and gold to 500. So a trial
//! ends when `gameTime` goes back, when level or CS drops, or when gold jumps to
//! the starting 500 at level 1 with no CS (a reset before the first kill, or the
//! game handing out starting gold).

use serde::{Deserialize, Serialize};

use crate::model::{Trial, TrialStatus};

/// Gold a fresh game or a practice-tool reset gives.
const STARTING_GOLD: f64 = 500.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub game_time: f64,
    pub gold: f64,
    pub level: u32,
    pub creep_score: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DetectConfig {
    /// Gold above passive income gained between two samples that counts as a monster kill.
    pub min_gold_gain: f64,
    /// Passive income per game second, taken off each gain.
    pub passive_gold_per_sec: f64,
    /// Seconds without a jump after which a cluster holding `camp_gold` is a kill.
    pub merge_window: f64,
    /// Gold a cluster needs to end after `merge_window`; a smaller one waits for more.
    pub camp_gold: f64,
    /// Seconds without a jump after which any cluster is a kill.
    pub max_camp_gap: f64,
    /// `gameTime` must drop by more than this to count as a new game.
    pub reset_tolerance: f64,
}

impl Default for DetectConfig {
    fn default() -> Self {
        Self {
            min_gold_gain: 5.0,
            passive_gold_per_sec: 2.04,
            merge_window: 2.0,
            camp_gold: 60.0,
            max_camp_gap: 10.0,
            reset_tolerance: 1.0,
        }
    }
}

/// Gold jumps not yet committed as a kill.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cluster {
    /// Game time of the latest jump.
    last: f64,
    gold: f64,
}

pub struct Tracker {
    cfg: DetectConfig,
    route_id: String,
    camp_count: usize,
    next_id: u64,
    prev: Option<Sample>,
    current: Option<Trial>,
    pending: Option<Cluster>,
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
            Some(p) if self.is_reset(&p, &s) => {
                closed = self.close();
                self.start(s.game_time);
            }
            Some(p) => {
                let passive = self.cfg.passive_gold_per_sec * (s.game_time - p.game_time).max(0.0);
                let gain = s.gold - p.gold - passive;
                if gain >= self.cfg.min_gold_gain && self.accepting() {
                    let gold = self.pending.map_or(0.0, |c| c.gold) + gain;
                    self.pending = Some(Cluster {
                        last: s.game_time,
                        gold,
                    });
                }
            }
            None => self.start(s.game_time),
        }
        if let Some(c) = self.pending {
            let quiet = s.game_time - c.last;
            if (quiet > self.cfg.merge_window && c.gold >= self.cfg.camp_gold)
                || quiet > self.cfg.max_camp_gap
            {
                self.push_kill(c.last);
            }
        }
        self.prev = Some(s);
        closed
    }

    fn is_reset(&self, p: &Sample, s: &Sample) -> bool {
        let starting_gold = s.gold == STARTING_GOLD
            && s.level == 1
            && s.creep_score == 0
            && (s.gold - p.gold).abs() >= self.cfg.min_gold_gain;
        s.game_time < p.game_time - self.cfg.reset_tolerance
            || s.level < p.level
            || s.creep_score < p.creep_score
            || starting_gold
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
        let at = self
            .pending
            .map(|c| c.last)
            .or(self.prev.map(|p| p.game_time));
        if let Some(t) = at {
            self.push_kill(t);
        }
    }

    /// Removes the last kill (or the uncommitted jumps), for a false detection.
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
        if let Some(c) = self.pending
            && self.accepting()
        {
            self.push_kill(c.last);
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

    fn s(game_time: f64, gold: f64, level: u32, creep_score: u32) -> Sample {
        Sample {
            game_time,
            gold,
            level,
            creep_score,
        }
    }

    fn tracker(camps: usize) -> Tracker {
        Tracker::new(DetectConfig::default(), "r".into(), camps, 1)
    }

    /// Feeds samples every 0.25 s from `from` to `to` with constant gold, level and CS.
    fn idle(t: &mut Tracker, from: f64, to: f64, gold: f64, level: u32, cs: u32) {
        let mut g = from;
        while g <= to {
            t.feed(s(g, gold, level, cs));
            g += 0.25;
        }
    }

    #[test]
    fn passive_gold_is_not_a_kill() {
        let mut t = tracker(2);
        let mut gold = 500.0;
        let mut g = 90.0;
        let mut odd = false;
        while g < 120.0 {
            t.feed(s(g, gold, 1, 0));
            // 1.02 every 0.5 s, as measured in the practice tool.
            if odd {
                gold += 1.02;
            }
            odd = !odd;
            g += 0.25;
        }
        assert!(t.current().unwrap().kills.is_empty());
    }

    #[test]
    fn fast_forward_passive_gold_is_not_a_kill() {
        // The 30 s skip moves gameTime 2 s per poll.
        let mut t = tracker(2);
        let mut gold = 100.0;
        let mut g = 70.0;
        while g < 100.0 {
            t.feed(s(g, gold, 1, 0));
            gold += 4.08;
            g += 2.0;
        }
        assert!(t.current().unwrap().kills.is_empty());
    }

    #[test]
    fn multi_monster_camp_counts_once_at_last_jump() {
        let mut t = tracker(2);
        idle(&mut t, 90.0, 100.0, 300.0, 2, 0);
        t.feed(s(100.25, 315.0, 2, 0)); // small wolf
        idle(&mut t, 100.5, 103.0, 315.0, 2, 0);
        t.feed(s(103.25, 330.0, 2, 10)); // small wolf, 3 s later
        idle(&mut t, 103.5, 110.0, 330.0, 2, 10);
        t.feed(s(110.25, 385.0, 3, 10)); // big wolf, 7 s later
        idle(&mut t, 110.5, 115.0, 385.0, 3, 10);
        assert_eq!(t.current().unwrap().kills, vec![110.25]);
    }

    #[test]
    fn small_cluster_ends_after_max_gap() {
        let mut t = tracker(2);
        idle(&mut t, 90.0, 100.0, 300.0, 2, 0);
        t.feed(s(100.25, 308.0, 2, 0));
        t.feed(s(100.5, 332.0, 2, 0));
        idle(&mut t, 100.75, 110.25, 332.0, 2, 0);
        assert!(t.current().unwrap().kills.is_empty(), "waits for more gold");
        idle(&mut t, 110.5, 111.0, 332.0, 2, 0);
        assert_eq!(t.current().unwrap().kills, vec![100.5]);
    }

    #[test]
    fn creep_score_alone_is_not_a_kill() {
        let mut t = tracker(1);
        idle(&mut t, 90.0, 95.0, 300.0, 2, 0);
        idle(&mut t, 95.25, 110.0, 300.0, 2, 10);
        assert!(t.current().unwrap().kills.is_empty());
    }

    #[test]
    fn level_drop_is_a_reset_even_without_time_going_back() {
        let mut t = tracker(3);
        idle(&mut t, 90.0, 95.0, 400.0, 1, 0);
        t.feed(s(95.25, 490.0, 2, 0));
        idle(&mut t, 95.5, 99.0, 490.0, 2, 0);
        let closed = t
            .feed(s(99.25, 500.0, 1, 0))
            .expect("reset closes the trial");
        assert_eq!(closed.kills, vec![95.25]);
        assert_eq!(closed.status, TrialStatus::Aborted);
        let next = t.current().unwrap();
        assert_ne!(next.id, closed.id);
        assert!(next.kills.is_empty());
        assert_eq!(next.started_at, 99.25);
    }

    #[test]
    fn creep_score_drop_is_a_reset() {
        let mut t = tracker(3);
        idle(&mut t, 90.0, 95.0, 400.0, 2, 10);
        t.feed(s(95.25, 490.0, 2, 10));
        let closed = t
            .feed(s(95.5, 486.0, 2, 0))
            .expect("reset closes the trial");
        assert_eq!(
            closed.kills,
            vec![95.25],
            "pending jump is committed on close"
        );
        assert_eq!(t.current().unwrap().started_at, 95.5);
    }

    #[test]
    fn time_going_back_is_a_new_game() {
        let mut t = tracker(3);
        idle(&mut t, 90.0, 95.0, 400.0, 1, 0);
        t.feed(s(95.25, 490.0, 2, 0));
        idle(&mut t, 95.5, 99.0, 490.0, 2, 0);
        let closed = t
            .feed(s(0.5, 0.0, 2, 0))
            .expect("new game closes the trial");
        assert_eq!(closed.kills, vec![95.25]);
        assert_eq!(t.current().unwrap().started_at, 0.5);
    }

    #[test]
    fn starting_gold_restarts_an_empty_trial() {
        let mut t = tracker(3);
        t.feed(s(0.01, 0.0, 1, 0));
        t.feed(s(0.21, 500.0, 1, 0));
        let trial = t.current().unwrap();
        assert!(trial.kills.is_empty(), "starting gold is not a kill");
        assert_eq!(trial.started_at, 0.21);
        // Bought items, then reset before the first camp.
        idle(&mut t, 2.0, 40.0, 50.0, 1, 0);
        assert_eq!(t.feed(s(40.25, 500.0, 1, 0)), None);
        assert_eq!(t.current().unwrap().started_at, 40.25);
    }

    #[test]
    fn reset_without_kills_drops_the_trial() {
        let mut t = tracker(3);
        idle(&mut t, 90.0, 95.0, 300.0, 2, 0);
        assert_eq!(t.feed(s(95.25, 500.0, 1, 0)), None);
    }

    #[test]
    fn completed_trial_ignores_later_gains() {
        let mut t = tracker(1);
        idle(&mut t, 90.0, 92.0, 400.0, 1, 0);
        t.feed(s(92.25, 490.0, 2, 0));
        idle(&mut t, 92.5, 96.0, 490.0, 2, 0);
        t.feed(s(96.25, 600.0, 2, 0));
        idle(&mut t, 96.5, 100.0, 600.0, 2, 0);
        let trial = t.current().unwrap();
        assert_eq!(trial.kills, vec![92.25]);
        let closed = t.feed(s(100.25, 500.0, 1, 0)).unwrap();
        assert_eq!(closed.status, TrialStatus::Completed);
    }

    #[test]
    fn manual_split_and_undo() {
        let mut t = tracker(2);
        idle(&mut t, 90.0, 95.0, 400.0, 1, 0);
        t.manual_split();
        assert_eq!(t.current().unwrap().kills, vec![95.0]);
        t.undo();
        assert!(t.current().unwrap().kills.is_empty());
    }

    #[test]
    fn manual_split_uses_pending_jump_time() {
        let mut t = tracker(2);
        idle(&mut t, 90.0, 95.0, 400.0, 1, 0);
        t.feed(s(95.25, 490.0, 2, 0));
        t.feed(s(95.5, 490.0, 2, 0));
        t.manual_split();
        assert_eq!(t.current().unwrap().kills, vec![95.25]);
    }

    #[test]
    fn disconnect_closes_and_reconnect_starts_fresh() {
        let mut t = tracker(2);
        idle(&mut t, 90.0, 92.0, 400.0, 1, 0);
        t.feed(s(92.25, 490.0, 2, 0));
        idle(&mut t, 92.5, 95.0, 490.0, 2, 0);
        let closed = t.disconnect().unwrap();
        assert_eq!(closed.status, TrialStatus::Aborted);
        assert!(t.current().is_none());
        t.feed(s(10.0, 500.0, 1, 0));
        assert!(t.current().unwrap().kills.is_empty());
    }

    /// Replays a fixture made by `probe/to_fixture.py` the way the poll loop
    /// does (8 failed polls in a row disconnect). Returns every closed trial
    /// plus the one still running.
    fn replay(fixture: &str, camps: usize) -> Vec<Trial> {
        let mut t = tracker(camps);
        let mut trials = Vec::new();
        let mut failures = 0;
        for line in fixture.lines() {
            if line == "-" {
                failures += 1;
                if failures == 8 {
                    trials.extend(t.disconnect());
                }
                continue;
            }
            failures = 0;
            let f: Vec<&str> = line.split(',').collect();
            trials.extend(t.feed(s(
                f[0].parse().unwrap(),
                f[1].parse().unwrap(),
                f[2].parse().unwrap(),
                f[3].parse().unwrap(),
            )));
        }
        trials.extend(t.current().cloned().filter(|t| !t.kills.is_empty()));
        trials
    }

    /// Kill times in seconds since the trial began, to 0.1 s.
    fn relative(trial: &Trial) -> Vec<f64> {
        trial
            .kills
            .iter()
            .map(|k| ((k - trial.started_at) * 10.0).round() / 10.0)
            .collect()
    }

    /// Practice tool, Talon, blue → gromp → wolves → raptors → red → krugs:
    /// full clear, reset, full clear, reset.
    #[test]
    fn probe_run1_two_full_clears() {
        let trials = replay(include_str!("../fixtures/probe-run1.csv"), 6);
        assert_eq!(trials.len(), 2, "{trials:?}");
        for trial in &trials {
            assert_eq!(trial.status, TrialStatus::Completed);
            assert_eq!(trial.kills.len(), 6);
        }
        // The first trial starts when the game hands out starting gold, the
        // second at the reset, which leaves gameTime running.
        assert_eq!(trials[0].started_at, 0.22);
        assert_eq!(trials[1].started_at, 192.41);
        assert_eq!(
            relative(&trials[0]),
            vec![81.8, 102.8, 126.4, 143.7, 164.3, 184.6]
        );
        assert_eq!(
            relative(&trials[1]),
            vec![78.4, 101.0, 122.8, 145.1, 163.7, 181.2]
        );
    }

    /// The previous game's tail, a new game with a 30 s skip, then a reset
    /// after blue, gromp and wolves.
    #[test]
    fn probe_run2_reset_mid_clear_is_aborted() {
        let trials = replay(include_str!("../fixtures/probe-run2.csv"), 6);
        assert_eq!(trials.len(), 1, "{trials:?}");
        let trial = &trials[0];
        assert_eq!(trial.status, TrialStatus::Aborted);
        assert_eq!(trial.started_at, 0.21);
        assert_eq!(relative(trial), vec![100.5, 126.1, 149.7]);
    }
}
