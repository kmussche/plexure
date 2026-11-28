//! How far a running node says it is, and how long it will take, estimated like
//! `tqdm` does: from the rate since it first said something.

use serde::{Deserialize, Serialize};

/// How far a run is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    /// The amount done.
    pub n: f64,
    /// The amount there is to do, if that is known.
    #[serde(default)]
    pub total: Option<f64>,
    /// The seconds it is estimated to still take; `None` if that cannot be said.
    #[serde(default)]
    pub remaining_secs: Option<f64>,
}

impl Progress {
    /// How much of it is done, from 0 to 1, if the total is known.
    pub fn fraction(&self) -> Option<f64> {
        let total = self.total.filter(|&total| total > 0.0)?;
        Some((self.n / total).clamp(0.0, 1.0))
    }

    /// A line saying how far it is, `since` seconds after this was so.
    pub fn describe(&self, since: f64) -> String {
        let mut text = match (self.fraction(), self.total) {
            (Some(fraction), Some(total)) => format!(
                "{}% ({}/{})",
                // 100% only once it is all done.
                (fraction * 100.0).floor(),
                amount(self.n),
                amount(total)
            ),
            _ => format!("{} done", amount(self.n)),
        };
        if let Some(remaining) = self.remaining_secs {
            text += &format!(" · {} left", duration((remaining - since).max(0.0)));
        }
        text
    }
}

fn amount(value: f64) -> String {
    if value == value.trunc() {
        format!("{value}")
    } else {
        format!("{value:.2}")
    }
}

/// `seconds` in the two largest units which matter.
fn duration(seconds: f64) -> String {
    let seconds = seconds.round() as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours} h {minutes:02} min")
    } else if minutes > 0 {
        format!("{minutes} min {seconds:02} s")
    } else {
        format!("{seconds} s")
    }
}

/// What a run has said so far. Times are in seconds from any fixed moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tracker {
    /// The amount and time which the rate is measured from.
    first: (f64, f64),
    n: f64,
    total: Option<f64>,
    /// When `n` was said.
    at: f64,
}

impl Tracker {
    pub fn new(n: f64, total: Option<f64>, at: f64) -> Self {
        Self {
            first: (n, at),
            n,
            total,
            at,
        }
    }

    pub fn update(&mut self, n: f64, total: Option<f64>, at: f64) {
        // Going back is the start of something else, with a rate of its own.
        if n < self.n {
            self.first = (n, at);
        }
        self.n = n;
        self.total = total;
        self.at = at;
    }

    /// What is known at time `now`.
    pub fn progress(&self, now: f64) -> Progress {
        let (n, at) = self.first;
        let rate = (self.n - n) / (self.at - at);
        let remaining_secs = self
            .total
            .filter(|_| rate > 0.0 && rate.is_finite())
            .map(|total| ((total - self.n) / rate - (now - self.at)).max(0.0));
        Progress {
            n: self.n,
            total: self.total,
            remaining_secs,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_from_the_rate_since_the_first_report() {
        // Resumed halfway: what was done before does not count.
        let mut tracker = Tracker::new(500.0, Some(1000.0), 10.0);
        assert_eq!(tracker.progress(10.0).remaining_secs, None);
        tracker.update(600.0, Some(1000.0), 20.0);
        assert_eq!(tracker.progress(20.0).remaining_secs, Some(40.0));
        // The time since counts down.
        assert_eq!(tracker.progress(30.0).remaining_secs, Some(30.0));
        assert_eq!(tracker.progress(100.0).remaining_secs, Some(0.0));
    }

    #[test]
    fn going_back_measures_anew() {
        let mut tracker = Tracker::new(0.0, Some(10.0), 0.0);
        tracker.update(10.0, Some(10.0), 1.0);
        tracker.update(0.0, Some(10.0), 2.0);
        assert_eq!(tracker.progress(2.0).remaining_secs, None);
        tracker.update(1.0, Some(10.0), 4.0);
        assert_eq!(tracker.progress(4.0).remaining_secs, Some(18.0));
    }

    #[test]
    fn describes_with_and_without_a_total() {
        let progress = Progress {
            n: 999.0,
            total: Some(1000.0),
            remaining_secs: Some(3725.0),
        };
        assert_eq!(progress.describe(5.0), "99% (999/1000) · 1 h 02 min left");
        let progress = Progress {
            n: 1.5,
            total: None,
            remaining_secs: None,
        };
        assert_eq!(progress.describe(0.0), "1.50 done");
        assert_eq!(duration(65.0), "1 min 05 s");
    }
}
