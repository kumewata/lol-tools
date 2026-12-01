//! Stand-in for OSes without a capture backend: nothing is ever recorded.

use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

use super::{EncodeConfig, TICKS_PER_SEC};

pub const SUPPORTED: bool = false;

/// 100 ns ticks since the first call, so poll times still read as ticks.
pub fn ticks_now() -> i64 {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    let elapsed = ORIGIN.get_or_init(Instant::now).elapsed();
    (elapsed.as_nanos() / (1_000_000_000 / TICKS_PER_SEC as u128)) as i64
}

pub fn find_game_window() -> Option<isize> {
    None
}

pub fn free_bytes(_dir: &Path) -> Option<u64> {
    None
}

pub struct Capture;

impl Capture {
    pub fn start(_window: isize, _video: &Path, _config: EncodeConfig) -> Result<Self, String> {
        Err("この OS では録画できません".into())
    }

    pub fn first_frame(&self) -> Option<i64> {
        None
    }

    pub fn failure(&self) -> Option<String> {
        None
    }

    pub fn stop(&mut self) -> Result<Option<i64>, String> {
        Ok(None)
    }
}
