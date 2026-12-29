use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlideshowConfig {
    interval_secs: u64,
    pub loop_playback: bool,
}

impl SlideshowConfig {
    pub fn new(interval_secs: u64, loop_playback: bool) -> Self {
        Self {
            interval_secs: interval_secs.clamp(1, 60),
            loop_playback,
        }
    }

    pub fn interval_secs(self) -> u64 {
        self.interval_secs
    }
}

#[derive(Debug, Clone, Copy)]
enum Playback {
    Stopped,
    Playing(Duration),
    Paused(Duration),
}

/// All timestamps are relative to the same monotonic clock origin.
#[derive(Debug)]
pub struct SlideshowState {
    config: SlideshowConfig,
    playback: Playback,
}

impl SlideshowState {
    pub fn new(config: SlideshowConfig) -> Self {
        Self {
            config,
            playback: Playback::Stopped,
        }
    }

    pub fn next_deadline(&self) -> Option<Duration> {
        match self.playback {
            Playback::Playing(deadline) => Some(deadline),
            _ => None,
        }
    }

    pub fn is_paused(&self) -> bool {
        matches!(self.playback, Playback::Paused(_))
    }

    pub fn play(&mut self, now: Duration) {
        let remaining = match self.playback {
            Playback::Playing(_) => return,
            Playback::Paused(remaining) => remaining,
            Playback::Stopped => Duration::from_secs(self.config.interval_secs),
        };
        self.playback = Playback::Playing(now.saturating_add(remaining));
    }

    pub fn pause(&mut self, now: Duration) {
        if let Some(deadline) = self.next_deadline() {
            self.playback = Playback::Paused(deadline.saturating_sub(now));
        }
    }

    /// Returns at most one new index, even after a delayed tick.
    pub fn advance(&mut self, now: Duration, current: usize, count: usize) -> Option<usize> {
        let deadline = self.next_deadline()?;
        if current >= count || (!self.config.loop_playback && current == count - 1) {
            self.playback = Playback::Stopped;
            return None;
        }
        if now < deadline {
            return None;
        }
        let next = (current + 1) % count;
        self.playback = if !self.config.loop_playback && next == count - 1 {
            Playback::Stopped
        } else {
            Playback::Playing(now.saturating_add(Duration::from_secs(self.config.interval_secs)))
        };
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_and_paused_remainder() {
        assert_eq!(SlideshowConfig::new(0, false).interval_secs(), 1);
        assert_eq!(SlideshowConfig::new(u64::MAX, false).interval_secs(), 60);
        let mut state = SlideshowState::new(SlideshowConfig::new(3, true));
        state.play(Duration::ZERO);
        state.pause(Duration::from_millis(1200));
        assert!(state.is_paused());
        assert_eq!(state.advance(Duration::from_secs(9), 0, 3), None);
        state.play(Duration::from_secs(10));
        assert_eq!(state.next_deadline(), Some(Duration::from_millis(11800)));
        assert_eq!(state.advance(Duration::from_secs(11), 0, 3), None);
        assert_eq!(state.advance(Duration::from_secs(100), 0, 3), Some(1));
        assert_eq!(state.advance(Duration::from_secs(100), 1, 3), None);
        assert_eq!(state.advance(Duration::from_secs(103), 2, 3), Some(0));
    }

    #[test]
    fn stops_on_last_slide_or_empty_list() {
        let mut state = SlideshowState::new(SlideshowConfig::new(1, false));
        state.play(Duration::ZERO);
        assert_eq!(state.advance(Duration::from_secs(1), 0, 2), Some(1));
        assert_eq!(state.next_deadline(), None);
        state.play(Duration::ZERO);
        assert_eq!(state.advance(Duration::ZERO, 0, 0), None);
        assert_eq!(state.next_deadline(), None);
    }
}
