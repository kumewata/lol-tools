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
//!
//! Gold that comes in before the next camp has spawned (0:55 after the trial
//! began, gromp 1:07) cannot be that camp's: it is the shop (an undone
//! purchase or a sale right after a reset). It is not gathered, and no kill is
//! recorded before its camp spawned.
//!
//! The first attack on a camp is not in the API, so the time the champion
//! starts taking damage stands in for it: the hit of camp `i` is the first
//! sample after kill `i - 1` (or after the trial began) whose health went down.
//! A level-up raises current and max health together, so the rise in max health
//! is taken off before looking for a drop; regeneration only adds health and
//! never counts.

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
    /// `None` when the API (or an old fixture) gives no health.
    pub health: Option<Health>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Health {
    pub current: f64,
    pub max: f64,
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
    /// Health lost between two samples (after taking off a level-up's rise)
    /// that counts as taking damage.
    pub min_health_drop: f64,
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
            min_health_drop: 0.5,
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
    /// Seconds from the trial start until each route camp first spawns.
    spawns: Vec<f64>,
    next_id: u64,
    prev: Option<Sample>,
    current: Option<Trial>,
    pending: Option<Cluster>,
    /// First health drop since the last kill (or the trial start).
    first_hit: Option<f64>,
    /// First health drop after `pending`'s latest jump: when that cluster
    /// becomes a kill, this is where the next camp's hit starts.
    hit_after_pending: Option<f64>,
}

impl Tracker {
    pub fn new(cfg: DetectConfig, route_id: String, spawns: Vec<f64>, first_id: u64) -> Self {
        Self {
            cfg,
            route_id,
            spawns,
            next_id: first_id,
            prev: None,
            current: None,
            pending: None,
            first_hit: None,
            hit_after_pending: None,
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
                if gain >= self.cfg.min_gold_gain && self.spawned(s.game_time) {
                    let gold = self.pending.map_or(0.0, |c| c.gold) + gain;
                    self.pending = Some(Cluster {
                        last: s.game_time,
                        gold,
                    });
                    self.hit_after_pending = None;
                }
                if self.took_damage(&p, &s) && self.accepting() {
                    self.record_hit(s.game_time);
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

    fn took_damage(&self, p: &Sample, s: &Sample) -> bool {
        let (Some(a), Some(b)) = (p.health, s.health) else {
            return false;
        };
        let level_up = (b.max - a.max).max(0.0);
        a.current + level_up - b.current >= self.cfg.min_health_drop
    }

    fn record_hit(&mut self, t: f64) {
        self.first_hit.get_or_insert(t);
        // A drop in the same sample as the latest jump may still be the dying
        // camp, so only a later one starts the next camp.
        if self.pending.is_some_and(|c| t > c.last) {
            self.hit_after_pending.get_or_insert(t);
        }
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

    /// Notes the wall-clock start of the running trial once: `now_ms` is when
    /// the latest sample was read, so the start is that minus the game time
    /// since the trial began.
    pub fn stamp_start(&mut self, now_ms: u64) {
        let (Some(trial), Some(p)) = (self.current.as_mut(), self.prev) else {
            return;
        };
        if trial.started_at_ms.is_none() {
            let since_ms = ((p.game_time - trial.started_at).max(0.0) * 1000.0) as u64;
            trial.started_at_ms = Some(now_ms.saturating_sub(since_ms));
        }
    }

    /// Notes the champion of the running trial once, from the latest poll.
    /// A trial keeps the champion it started with.
    pub fn stamp_champion(&mut self, champion: Option<&str>) {
        if let (Some(trial), Some(name)) = (self.current.as_mut(), champion)
            && trial.champion.is_none()
        {
            trial.champion = Some(name.to_string());
        }
    }

    /// Links the running trial to the recording being made, once: a trial
    /// keeps the recording it started in.
    pub fn stamp_recording(&mut self, id: Option<&str>) {
        if let (Some(trial), Some(id)) = (self.current.as_mut(), id)
            && trial.recording.is_none()
        {
            trial.recording = Some(id.to_string());
        }
    }

    /// The game went away (closed, loading screen). Closes the trial.
    pub fn disconnect(&mut self) -> Option<Trial> {
        self.prev = None;
        self.close()
    }

    /// Switches route. The running trial is closed; the next sample starts a new one.
    pub fn set_route(&mut self, route_id: String, spawns: Vec<f64>) -> Option<Trial> {
        let closed = self.close();
        self.route_id = route_id;
        self.spawns = spawns;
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
            self.hit_after_pending = None;
            return;
        }
        if let Some(trial) = self.current.as_mut() {
            if trial.kills.pop().is_some() {
                // The camp is not cleared after all, so its hit is the current one again.
                let hit = trial.hits.pop().flatten();
                self.first_hit = hit.or(self.first_hit);
            }
            trial.status = TrialStatus::InProgress;
        }
    }

    fn accepting(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|t| t.kills.len() < self.spawns.len())
    }

    /// Whether the next camp of the running trial is up at game time `t`.
    fn spawned(&self, t: f64) -> bool {
        self.current.as_ref().is_some_and(|trial| {
            self.spawns
                .get(trial.kills.len())
                .is_some_and(|&spawn| t - trial.started_at >= spawn)
        })
    }

    fn start(&mut self, game_time: f64) {
        self.pending = None;
        self.first_hit = None;
        self.hit_after_pending = None;
        self.current = Some(Trial {
            id: self.next_id,
            route_id: self.route_id.clone(),
            started_at: game_time,
            started_at_ms: None,
            kills: Vec::new(),
            hits: Vec::new(),
            status: TrialStatus::InProgress,
            marks: Vec::new(),
            recording: None,
            champion: None,
            excluded: false,
        });
        self.next_id += 1;
    }

    fn push_kill(&mut self, t: f64) {
        self.pending = None;
        if !self.spawned(t) {
            return;
        }
        // A first drop after `t` came after this camp's last jump, so it is the next camp's.
        let hit = self.first_hit.filter(|&h| h <= t);
        self.first_hit = self.hit_after_pending.take().filter(|&h| h > t);
        if let Some(trial) = self.current.as_mut() {
            trial.hits.push(hit);
            trial.kills.push(t);
            if trial.kills.len() >= self.spawns.len() {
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
    use crate::model::builtin_routes;

    fn s(game_time: f64, gold: f64, level: u32, creep_score: u32) -> Sample {
        Sample {
            game_time,
            gold,
            level,
            creep_score,
            health: None,
        }
    }

    fn hp(sample: Sample, current: f64, max: f64) -> Sample {
        Sample {
            health: Some(Health { current, max }),
            ..sample
        }
    }

    fn tracker(camps: usize) -> Tracker {
        Tracker::new(DetectConfig::default(), "r".into(), vec![0.0; camps], 1)
    }

    /// A tracker on a route whose camps spawn as in the game (0:55, gromp 1:07).
    fn route_tracker(camps: &[crate::model::Camp]) -> Tracker {
        let spawns = camps.iter().map(|c| c.first_spawn()).collect();
        Tracker::new(DetectConfig::default(), "r".into(), spawns, 1)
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
    fn stamps_the_wall_clock_start_once_per_trial() {
        let mut t = tracker(2);
        t.stamp_start(5_000);
        assert!(t.current().is_none());
        t.feed(s(10.0, 500.0, 1, 0));
        t.feed(s(10.5, 500.0, 1, 0));
        t.stamp_start(1_000_500);
        assert_eq!(t.current().unwrap().started_at_ms, Some(1_000_000));
        t.feed(s(11.0, 500.0, 1, 0));
        t.stamp_start(1_001_000);
        assert_eq!(t.current().unwrap().started_at_ms, Some(1_000_000));
        // A practice-tool reset starts a new trial with its own start.
        t.feed(s(2.0, 500.0, 1, 0));
        t.stamp_start(1_002_000);
        assert_eq!(t.current().unwrap().started_at_ms, Some(1_002_000));
    }

    #[test]
    fn stamps_the_champion_once_per_trial() {
        let mut t = tracker(2);
        t.stamp_champion(Some("Talon"));
        assert!(t.current().is_none());
        t.feed(s(10.0, 500.0, 1, 0));
        t.stamp_champion(None);
        assert_eq!(t.current().unwrap().champion, None);
        t.stamp_champion(Some("Talon"));
        t.stamp_champion(Some("Kayn"));
        assert_eq!(t.current().unwrap().champion.as_deref(), Some("Talon"));
        // A reset starts a new trial with the champion read after it.
        t.feed(s(2.0, 500.0, 1, 0));
        assert_eq!(t.current().unwrap().champion, None);
        t.stamp_champion(Some("Kayn"));
        assert_eq!(t.current().unwrap().champion.as_deref(), Some("Kayn"));
    }

    #[test]
    fn links_each_trial_to_the_recording_it_started_in() {
        let mut t = tracker(2);
        t.stamp_recording(Some("rec-1"));
        assert!(t.current().is_none());
        t.feed(s(10.0, 500.0, 1, 0));
        // Recording started a little after the game: linked once it runs.
        t.stamp_recording(None);
        assert_eq!(t.current().unwrap().recording, None);
        t.stamp_recording(Some("rec-1"));
        t.stamp_recording(Some("rec-2"));
        assert_eq!(t.current().unwrap().recording.as_deref(), Some("rec-1"));
        // A reset starts a new trial in the same recording.
        t.feed(s(2.0, 500.0, 1, 0));
        assert_eq!(t.current().unwrap().recording, None);
        t.stamp_recording(Some("rec-1"));
        assert_eq!(t.current().unwrap().recording.as_deref(), Some("rec-1"));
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

    /// Reset, buy the starting item and undo the purchase (a refund the API
    /// shows as gold coming in), reset again: the refund is no camp.
    #[test]
    fn refund_right_after_a_reset_is_not_a_kill() {
        let mut t = route_tracker(&blue_route());
        idle(&mut t, 180.0, 190.0, 816.0, 3, 20);
        t.feed(s(190.25, 500.0, 1, 0)); // reset
        idle(&mut t, 190.5, 191.0, 500.0, 1, 0);
        t.feed(s(191.25, 50.0, 1, 0)); // bought the jungle item
        idle(&mut t, 191.5, 191.5, 50.0, 1, 0);
        t.feed(s(191.75, 452.0, 1, 0)); // undid it: +402 gold, not 500
        idle(&mut t, 192.0, 200.0, 452.0, 1, 0);
        // Reset again before any camp spawned.
        assert_eq!(t.feed(s(200.25, 500.0, 1, 0)), None);
    }

    #[test]
    fn no_kill_before_its_camp_spawns() {
        use crate::model::Camp::{Blue, Gromp};
        // Gromp first: up at 1:07, not 0:55.
        let mut t = route_tracker(&[Gromp, Blue]);
        idle(&mut t, 0.0, 60.0, 500.0, 1, 0);
        t.feed(s(60.25, 590.0, 1, 0)); // a sale at 1:00
        idle(&mut t, 60.5, 66.0, 590.0, 1, 0);
        t.manual_split(); // and a stray click
        assert!(t.current().unwrap().kills.is_empty());
        idle(&mut t, 66.25, 80.0, 590.0, 1, 0);
        t.feed(s(80.25, 680.0, 2, 0)); // gromp
        idle(&mut t, 80.5, 85.0, 680.0, 2, 0);
        assert_eq!(t.current().unwrap().kills, vec![80.25]);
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

    /// The camps of the probe runs: blue → gromp → wolves → raptors → red → krugs.
    fn blue_route() -> Vec<crate::model::Camp> {
        builtin_routes()
            .into_iter()
            .find(|r| r.id == "blue-6")
            .unwrap()
            .camps
    }

    /// Replays a fixture made by `probe/to_fixture.py` the way the poll loop
    /// does (8 failed polls in a row disconnect). Returns every closed trial
    /// plus the one still running.
    fn replay(fixture: &str) -> Vec<Trial> {
        let mut t = route_tracker(&blue_route());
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
            let mut sample = s(
                f[0].parse().unwrap(),
                f[1].parse().unwrap(),
                f[2].parse().unwrap(),
                f[3].parse().unwrap(),
            );
            if f.len() == 6 {
                sample = hp(sample, f[4].parse().unwrap(), f[5].parse().unwrap());
            }
            trials.extend(t.feed(sample));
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
        let trials = replay(include_str!("../fixtures/probe-run1.csv"));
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
        // This log has no health, so no camp gets a hit.
        assert!(trials.iter().all(|t| t.hits == vec![None; 6]));
    }

    /// The previous game's tail, a new game with a 30 s skip, then a reset
    /// after blue, gromp and wolves.
    #[test]
    fn probe_run2_reset_mid_clear_is_aborted() {
        let trials = replay(include_str!("../fixtures/probe-run2.csv"));
        assert_eq!(trials.len(), 1, "{trials:?}");
        let trial = &trials[0];
        assert_eq!(trial.status, TrialStatus::Aborted);
        assert_eq!(trial.started_at, 0.21);
        assert_eq!(relative(trial), vec![100.5, 126.1, 149.7]);
    }

    /// Hit times in seconds since the trial began, to 0.1 s.
    fn relative_hits(trial: &Trial) -> Vec<Option<f64>> {
        trial
            .hits
            .iter()
            .map(|h| h.map(|h| ((h - trial.started_at) * 10.0).round() / 10.0))
            .collect()
    }

    /// Feeds samples every 0.25 s with constant gold and health.
    fn idle_hp(t: &mut Tracker, from: f64, to: f64, gold: f64, health: f64, max: f64) {
        let mut g = from;
        while g <= to {
            t.feed(hp(s(g, gold, 1, 0), health, max));
            g += 0.25;
        }
    }

    #[test]
    fn hit_is_the_first_drop_after_the_previous_kill() {
        let mut t = tracker(2);
        idle_hp(&mut t, 50.0, 55.0, 300.0, 700.0, 700.0);
        t.feed(hp(s(55.25, 300.0, 1, 0), 702.0, 700.0)); // regeneration
        idle_hp(&mut t, 55.5, 56.0, 300.0, 702.0, 700.0);
        t.feed(hp(s(56.25, 300.0, 1, 0), 670.0, 700.0)); // first hit
        t.feed(hp(s(56.5, 300.0, 1, 0), 640.0, 700.0));
        idle_hp(&mut t, 56.75, 70.0, 300.0, 640.0, 700.0);
        t.feed(hp(s(70.25, 390.0, 1, 0), 640.0, 700.0)); // kill
        idle_hp(&mut t, 70.5, 75.0, 390.0, 640.0, 700.0);
        t.feed(hp(s(75.25, 390.0, 1, 0), 630.0, 700.0)); // next camp
        idle_hp(&mut t, 75.5, 80.0, 390.0, 630.0, 700.0);
        t.feed(hp(s(80.25, 480.0, 1, 0), 630.0, 700.0));
        idle_hp(&mut t, 80.5, 85.0, 480.0, 630.0, 700.0);
        let trial = t.current().unwrap();
        assert_eq!(trial.kills, vec![70.25, 80.25]);
        assert_eq!(trial.hits, vec![Some(56.25), Some(75.25)]);
    }

    #[test]
    fn level_up_is_not_a_heal_that_hides_damage() {
        let mut t = tracker(1);
        idle_hp(&mut t, 50.0, 55.0, 300.0, 500.0, 700.0);
        // Level-up alone: both rise by 80.
        t.feed(hp(s(55.25, 300.0, 1, 0), 580.0, 780.0));
        idle_hp(&mut t, 55.5, 56.0, 300.0, 580.0, 780.0);
        assert_eq!(t.first_hit, None);
        // Level-up while taking 30 damage: health rises by only 50.
        t.feed(hp(s(56.25, 300.0, 1, 0), 630.0, 860.0));
        assert_eq!(t.first_hit, Some(56.25));
    }

    #[test]
    fn drop_after_the_last_jump_belongs_to_the_next_camp() {
        let mut t = tracker(2);
        idle_hp(&mut t, 50.0, 55.0, 300.0, 700.0, 700.0);
        t.feed(hp(s(55.25, 300.0, 1, 0), 680.0, 700.0));
        idle_hp(&mut t, 55.5, 60.0, 300.0, 680.0, 700.0);
        // The kill's jump comes with a drop in the same sample; the next camp
        // hits before the cluster is committed.
        t.feed(hp(s(60.25, 390.0, 1, 0), 675.0, 700.0));
        t.feed(hp(s(60.5, 390.0, 1, 0), 675.0, 700.0));
        t.feed(hp(s(60.75, 390.0, 1, 0), 650.0, 700.0));
        idle_hp(&mut t, 61.0, 63.0, 390.0, 650.0, 700.0);
        assert_eq!(t.current().unwrap().kills, vec![60.25]);
        assert_eq!(t.current().unwrap().hits, vec![Some(55.25)]);
        assert_eq!(t.first_hit, Some(60.75));
    }

    #[test]
    fn undo_gives_the_camp_its_hit_back() {
        let mut t = tracker(2);
        idle_hp(&mut t, 50.0, 55.0, 300.0, 700.0, 700.0);
        t.feed(hp(s(55.25, 300.0, 1, 0), 680.0, 700.0));
        idle_hp(&mut t, 55.5, 60.0, 300.0, 680.0, 700.0);
        t.manual_split();
        assert_eq!(t.current().unwrap().hits, vec![Some(55.25)]);
        t.undo();
        assert!(t.current().unwrap().hits.is_empty());
        t.manual_split();
        assert_eq!(t.current().unwrap().hits, vec![Some(55.25)]);
    }

    /// Talon, blue → gromp → wolves → raptors → red → krugs with health:
    /// full clear, a reset after blue and part of the next camps, full clear.
    #[test]
    fn probe_run_hp1_hits_every_camp() {
        let trials = replay(include_str!("../fixtures/probe-run-hp1.csv"));
        let full: Vec<&Trial> = trials
            .iter()
            .filter(|t| t.status == TrialStatus::Completed)
            .collect();
        assert_eq!(full.len(), 2, "{trials:?}");
        assert_eq!(trials[1].status, TrialStatus::Aborted);
        assert_eq!(
            relative(full[0]),
            vec![78.8, 99.1, 121.5, 143.3, 165.4, 182.4]
        );
        assert_eq!(
            relative_hits(full[0]),
            [56.0, 81.1, 103.9, 127.5, 146.3, 166.6].map(Some)
        );
        assert_eq!(
            relative(full[1]),
            vec![79.6, 130.6, 150.1, 175.4, 203.3, 214.8]
        );
        assert_eq!(
            relative_hits(full[1]),
            [57.1, 80.6, 134.3, 158.4, 175.7, 203.8].map(Some)
        );
        for trial in full {
            let mut previous = trial.started_at;
            for (kill, hit) in trial.kills.iter().zip(&trial.hits) {
                let hit = hit.unwrap();
                assert!(previous < hit && hit <= *kill, "{trial:?}");
                previous = *kill;
            }
            // Gromp and krugs stand next to blue and red, so they are already
            // hitting back: the hit comes within one of their attacks.
            for i in [1, 5] {
                let travel = trial.hits[i].unwrap() - trial.kills[i - 1];
                assert!(travel < 2.5, "camp {i}: {travel}");
            }
            let kills: Vec<f64> = trial.kills.iter().map(|k| k - trial.started_at).collect();
            let hits: Vec<Option<f64>> = trial
                .hits
                .iter()
                .map(|h| h.map(|h| h - trial.started_at))
                .collect();
            let own = crate::compare::Times {
                kills: &kills,
                hits: &hits,
                leaves: &[],
            };
            for row in crate::compare::split_rows(&builtin_routes()[1].camps, own, None) {
                let (travel, fight) = (row.travel.unwrap(), row.fight.unwrap());
                assert!(travel >= 0.0 && fight > 0.0, "{row:?}");
                assert!((travel + fight - row.segment.unwrap()).abs() < 1e-9);
            }
        }
    }
}
