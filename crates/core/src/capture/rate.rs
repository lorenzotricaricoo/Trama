//! Checks that a stream delivers frames at the rate it declared, against the host time
//! stamps of its buffers.
//!
//! A device can change its sample rate under a running stream without the backend
//! noticing: AirPods used as microphone switch from A2DP to the headset profile, their
//! output drops from 48 to 24 kHz, and the process tap keeps delivering, now at 24 kHz,
//! while its format still says 48 kHz. Written as 48 kHz, the audio plays twice as fast.
//! The time stamps don't lie: [`RateWatch`] counts the frames per second of host time
//! and reports the rate the stream really runs at.

/// Length of one measurement, in host time.
const WINDOW_NS: f64 = 500e6;
/// Two measurements in a row must agree before the rate is changed: a short dropout
/// inside one window cannot switch it.
const WINDOWS_TO_SWITCH: u32 = 2;
/// A measured rate within this fraction of the current one is the current one: clock
/// drift is well under 0.1 %, time stamp jitter about 1 % of a window.
const TOLERANCE: f64 = 0.04;
/// How close a measured rate must be to a standard rate to be taken for it.
const SNAP: f64 = 0.02;
/// The lowest rate a stream may run at, to tell a gap from a slow stream.
const MIN_RATE: f64 = 8_000.0;
/// A jump in host time this much longer than a buffer is a gap, not jitter (callback
/// jitter is well under a millisecond): the writer fills it with silence, and the rate
/// watch, for a buffer at [`MIN_RATE`], starts its window over.
pub(super) const GAP_NS: f64 = 50e6;
/// An interval this many times longer than the median, for its frames, is a dropout
/// and is left out of the measurement.
const OUTLIER: f64 = 1.5;
/// Rates a device can run at.
const STANDARD_RATES: [u32; 13] = [
    8_000, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 88_200, 96_000, 176_400,
    192_000,
];

/// A rate change found by [`RateWatch::observe`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RateChange {
    /// The rate the stream really delivers at.
    pub rate: u32,
    /// Host time up to which the stream was known to deliver at the old rate: the
    /// first buffer, or the end of the last window that measured the old rate. The
    /// audio from there on was taken at the wrong rate.
    pub since_ns: f64,
    /// The `mark` passed with the buffer at `since_ns` (the writer's file position).
    pub since_mark: u64,
}

/// Measures the frame rate of one stream, buffer by buffer.
#[derive(Debug)]
pub(crate) struct RateWatch {
    rate: u32,
    /// Host time and mark of the first buffer of the current window.
    window: Option<(f64, u64)>,
    /// Host time and mark up to which the rate is known to be right.
    settled: (f64, u64),
    /// The intervals of the current window: frames of a buffer, and host time from its
    /// start to the start of the next.
    intervals: Vec<(u32, f64)>,
    /// The last buffer: host time and frames.
    last: Option<(f64, u32)>,
    /// The rate measured by the last windows, and how many in a row.
    candidate: Option<(u32, u32)>,
}

impl RateWatch {
    /// Watches a stream that declares `rate`.
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            window: None,
            settled: (0.0, 0),
            intervals: Vec::new(),
            last: None,
            candidate: None,
        }
    }

    /// The rate the stream runs at, as far as known.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Host time and mark up to which the stream is known to deliver at
    /// [`rate`](Self::rate): its first buffer, the end of the last window that measured
    /// that rate, or the last gap. What came after may still turn out to be at another
    /// rate.
    pub fn settled(&self) -> (f64, u64) {
        self.settled
    }

    /// The writer put `frames` of silence before the buffer just observed (the time lost
    /// at the wrong rate, after a [`RateChange`]): the marks taken with it move by as
    /// much, so the next check counts from where that buffer really starts.
    pub fn padded(&mut self, frames: u64) {
        self.settled.1 += frames;
        if let Some((_, mark)) = &mut self.window {
            *mark += frames;
        }
    }

    /// Takes the next buffer, of `frames` frames whose first was captured at `host_ns`,
    /// before it is written; `mark` is remembered with it. Returns the new rate when the
    /// stream turns out to deliver at another rate than [`rate`](Self::rate).
    pub fn observe(&mut self, host_ns: f64, frames: u32, mark: u64) -> Option<RateChange> {
        let previous = self.last.replace((host_ns, frames));
        let (Some((window_ns, _)), Some((last_ns, last_frames))) = (self.window, previous) else {
            self.restart(host_ns, mark);
            self.settled = (host_ns, mark);
            return None;
        };
        let interval = host_ns - last_ns;
        let longest = f64::from(last_frames) * 1e9 / MIN_RATE + GAP_NS;
        if interval <= 0.0 || interval > longest {
            // A gap or a jump back: what came before says nothing about the rate, and
            // the writer has filled the gap.
            self.restart(host_ns, mark);
            self.settled = (host_ns, mark);
            self.candidate = None;
            return None;
        }
        self.intervals.push((last_frames, interval));
        if host_ns - window_ns < WINDOW_NS {
            return None;
        }
        let measured = self.measure();
        self.restart(host_ns, mark);
        let Some(measured) = measured else {
            self.candidate = None;
            return None;
        };
        if (measured / f64::from(self.rate) - 1.0).abs() <= TOLERANCE {
            self.settled = (host_ns, mark);
            self.candidate = None;
            return None;
        }
        let Some(rate) = snap(measured) else {
            // Not a rate a device runs at: something else is wrong, not the rate.
            self.candidate = None;
            return None;
        };
        let count = match self.candidate {
            Some((r, n)) if r == rate => n + 1,
            _ => 1,
        };
        if count < WINDOWS_TO_SWITCH {
            self.candidate = Some((rate, count));
            return None;
        }
        self.candidate = None;
        self.rate = rate;
        let (since_ns, since_mark) = std::mem::replace(&mut self.settled, (host_ns, mark));
        Some(RateChange {
            rate,
            since_ns,
            since_mark,
        })
    }

    /// Frames per second of host time over the window, leaving out the intervals much
    /// longer than usual: a dropout of a few buffers is not a slower rate. `None` if too
    /// little is left.
    fn measure(&self) -> Option<f64> {
        let mut per_frame: Vec<f64> = self
            .intervals
            .iter()
            .map(|&(frames, interval)| interval / f64::from(frames.max(1)))
            .collect();
        per_frame.sort_by(f64::total_cmp);
        let median = *per_frame.get(per_frame.len() / 2)?;
        let (frames, elapsed) = self
            .intervals
            .iter()
            .filter(|&&(frames, interval)| interval <= OUTLIER * f64::from(frames) * median)
            .fold((0u64, 0.0), |(f, e), &(frames, interval)| {
                (f + u64::from(frames), e + interval)
            });
        (elapsed >= WINDOW_NS / 2.0).then(|| frames as f64 * 1e9 / elapsed)
    }

    fn restart(&mut self, host_ns: f64, mark: u64) {
        self.window = Some((host_ns, mark));
        self.intervals.clear();
    }
}

/// The standard rate within [`SNAP`] of `measured`, if any.
fn snap(measured: f64) -> Option<u32> {
    STANDARD_RATES
        .into_iter()
        .find(|&r| (measured / f64::from(r) - 1.0).abs() <= SNAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds `seconds` of 10 ms buffers delivered at `actual` Hz from `start_ns`; returns
    /// the changes and the host time after the last buffer.
    fn feed(
        watch: &mut RateWatch,
        start_ns: f64,
        actual: f64,
        frames: u32,
        seconds: f64,
    ) -> (Vec<RateChange>, f64) {
        let mut changes = Vec::new();
        let mut host = start_ns;
        let step = f64::from(frames) * 1e9 / actual;
        while host < start_ns + seconds * 1e9 {
            changes.extend(watch.observe(host, frames, host as u64));
            host += step;
        }
        (changes, host)
    }

    #[test]
    fn a_stream_at_its_rate_never_changes_even_with_drift_and_jitter() {
        let mut watch = RateWatch::new(48_000);
        let mut host = 0.0;
        for k in 0..6_000u64 {
            // 500 ppm fast, ±2 ms of jitter on every time stamp.
            let jitter = ((k * 7_919) % 41) as f64 / 10.0 - 2.0;
            assert_eq!(watch.observe(host + jitter * 1e6, 480, k), None);
            host += 480.0 * 1e9 / (48_000.0 * 1.0005);
        }
        assert_eq!(watch.rate(), 48_000);
    }

    #[test]
    fn finds_a_stream_running_at_half_its_declared_rate() {
        // The AirPods case: declared 48 kHz, delivering 24 kHz from the first buffer.
        let mut watch = RateWatch::new(48_000);
        let (changes, _) = feed(&mut watch, 5e9, 24_000.0, 240, 3.0);
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert_eq!(changes[0].rate, 24_000);
        assert_eq!(changes[0].since_ns, 5e9, "measured from the first buffer");
        assert_eq!(watch.rate(), 24_000);
    }

    #[test]
    fn follows_a_change_in_the_middle_of_the_stream() {
        let mut watch = RateWatch::new(48_000);
        let (changes, host) = feed(&mut watch, 0.0, 48_000.0, 480, 10.0);
        assert!(changes.is_empty());
        let (changes, _) = feed(&mut watch, host, 16_000.0, 160, 3.0);
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert_eq!(changes[0].rate, 16_000);
        // From the end of the last window measured at 48 kHz: at most one window before
        // the real change.
        assert!(changes[0].since_ns <= host, "{changes:?}");
        assert!(changes[0].since_ns > host - 500e6, "{changes:?}");
    }

    #[test]
    fn a_dropout_or_a_gap_is_not_a_rate_change() {
        let mut watch = RateWatch::new(48_000);
        let mut host = 0.0;
        for k in 0..2_000u64 {
            // A 40 ms dropout every 400 ms: counted, it would look like 44.1 kHz.
            if k % 40 == 39 {
                host += 40e6;
            }
            // And a one second gap now and then.
            if k % 700 == 699 {
                host += 1e9;
            }
            assert_eq!(watch.observe(host, 480, k), None, "buffer {k}");
            host += 10e6;
        }
        assert_eq!(watch.rate(), 48_000);
    }

    #[test]
    fn snaps_to_standard_rates_only() {
        assert_eq!(snap(23_900.0), Some(24_000));
        assert_eq!(snap(44_000.0), Some(44_100));
        assert_eq!(snap(36_000.0), None);
    }
}
