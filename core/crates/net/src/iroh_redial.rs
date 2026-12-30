use std::time::Duration;

const LONGEST_SECS: u64 = 60;

/// The dial loop's pause. It starts over only after a connection that reached
/// data-ready: one that merely connected may be refused again right away.
pub(super) struct Redial {
    secs: u64,
}

impl Redial {
    pub(super) fn new() -> Self {
        Self { secs: 1 }
    }

    pub(super) fn pause(&mut self, was_data_ready: bool) -> Duration {
        if was_data_ready {
            self.secs = 1;
        }
        let pause = Duration::from_secs(self.secs);
        self.secs = (self.secs * 2).min(LONGEST_SECS);
        pause
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pause_grows_until_a_connection_is_data_ready() {
        let mut redial = Redial::new();
        let secs = |redial: &mut Redial, ready| redial.pause(ready).as_secs();
        let refused: Vec<u64> = (0..8).map(|_| secs(&mut redial, false)).collect();
        assert_eq!(refused, [1, 2, 4, 8, 16, 32, 60, 60]);
        assert_eq!(secs(&mut redial, true), 1);
        assert_eq!(secs(&mut redial, false), 2);
    }
}
