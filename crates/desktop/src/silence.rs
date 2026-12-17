//! Optional, cancellable analysis of local long-form audio.
use anyhow::{Result, bail, ensure};
use std::sync::atomic::{AtomicBool, Ordering};

pub type Range = (u64, u64);

/// Find sustained quiet passages. Retain 250 ms at each edge to protect speech.
pub fn analyze(
    samples: impl Iterator<Item = f32>,
    rate: u32,
    channels: u16,
    cancel: &AtomicBool,
) -> Result<Vec<Range>> {
    ensure!(rate > 0 && channels > 0, "Invalid audio format");
    let window = (u64::from(rate) * u64::from(channels) / 50).max(1);
    let samples_per_second = u64::from(rate) * u64::from(channels);
    let mut ranges = Vec::new();
    let mut count = 0_u64;
    let mut sum = 0_f64;
    let mut in_window = 0_u64;
    let mut quiet_start = None;
    let mut close = |start: u64, end: u64| {
        if end.saturating_sub(start) >= 1500 && ranges.len() < 10_000 {
            ranges.push((start + 250, end - 250));
        }
    };
    for sample in samples {
        if count.is_multiple_of(4096) {
            if cancel.load(Ordering::Relaxed) {
                bail!("Silence analysis canceled");
            }
            if count / samples_per_second >= 8 * 3600 {
                bail!("Audio exceeds the eight hour analysis limit");
            }
        }
        count += 1;
        in_window += 1;
        let sample = if sample.is_finite() {
            sample as f64
        } else {
            1.0
        };
        sum += sample * sample;
        if in_window == window {
            let end = count.saturating_mul(1000) / samples_per_second;
            // RMS below -45 dBFS.
            if sum / (in_window as f64) < 0.0000316228 {
                quiet_start.get_or_insert(end.saturating_sub(20));
            } else if let Some(start) = quiet_start.take() {
                close(start, end.saturating_sub(20));
            }
            in_window = 0;
            sum = 0.0;
        }
    }
    if let Some(start) = quiet_start {
        close(start, count.saturating_mul(1000) / samples_per_second);
    }
    Ok(ranges)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_long_quiet_passages_are_skippable() {
        let samples = std::iter::repeat_n(0.5, 1000)
            .chain(std::iter::repeat_n(0.0, 2000))
            .chain(std::iter::repeat_n(0.5, 1000));
        assert_eq!(
            analyze(samples, 1000, 1, &AtomicBool::new(false)).unwrap(),
            vec![(1250, 2750)]
        );
        assert!(
            analyze(
                std::iter::repeat_n(0.0, 900),
                1000,
                1,
                &AtomicBool::new(false)
            )
            .unwrap()
            .is_empty()
        );
    }
    #[test]
    fn cancellation_is_honored() {
        assert!(
            analyze(
                std::iter::repeat_n(0.0, 100),
                1000,
                1,
                &AtomicBool::new(true)
            )
            .is_err()
        );
    }
}
