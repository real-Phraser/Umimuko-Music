use std::f32::consts::TAU;

/// Pure-Rust interleaved multi-channel WSOLA (Waveform Similarity Overlap-Add)
/// time-stretcher supporting `0.5..=2.0` playback rate without altering pitch.
pub struct WsolaTimeStretcher {
    sample_rate: u32,
    channels: usize,
    rate: f32,
    window_frames: usize,
    syn_hop: usize,
    search_radius: usize,
    hann: Vec<f32>,
    in_buf: Vec<f32>,
    in_pos: f64,
    prev_tail: Vec<f32>,
    has_prev: bool,
}

impl WsolaTimeStretcher {
    pub fn new(sample_rate: u32, channels: usize) -> Self {
        let sr = sample_rate.max(8000);
        let ch = channels.max(1);
        // ~40ms window (even number of frames for clean 50% overlap)
        let mut window_frames = ((sr as usize * 40) / 1000).max(256);
        if !window_frames.is_multiple_of(2) {
            window_frames += 1;
        }
        let syn_hop = window_frames / 2;
        let search_radius = ((sr as usize * 10) / 1000).max(32);

        let hann = (0..window_frames)
            .map(|i| 0.5 * (1.0 - (TAU * i as f32 / window_frames as f32).cos()))
            .collect();

        Self {
            sample_rate: sr,
            channels: ch,
            rate: 1.0,
            window_frames,
            syn_hop,
            search_radius,
            hann,
            in_buf: Vec::new(),
            in_pos: 0.0,
            prev_tail: vec![0.0; syn_hop * ch],
            has_prev: false,
        }
    }

    pub fn set_rate(&mut self, rate: f32) {
        let clamped = if rate.is_finite() {
            rate.clamp(0.5, 2.0)
        } else {
            1.0
        };
        if (self.rate - clamped).abs() > 1e-4 {
            let was_passthrough = self.is_passthrough();
            self.rate = clamped;
            if was_passthrough != self.is_passthrough() {
                self.reset();
            }
        }
    }

    #[inline]
    pub fn is_passthrough(&self) -> bool {
        (self.rate - 1.0).abs() < 1e-4
    }

    pub fn set_format(&mut self, sample_rate: u32, channels: usize) {
        let sr = sample_rate.max(8000);
        let ch = channels.max(1);
        if self.sample_rate != sr || self.channels != ch {
            let rate = self.rate;
            *self = Self::new(sr, ch);
            self.rate = rate;
        }
    }

    pub fn reset(&mut self) {
        self.in_buf.clear();
        self.in_pos = 0.0;
        self.prev_tail.fill(0.0);
        self.has_prev = false;
    }

    /// Feed interleaved input frames at `sample_rate`/`channels` and append
    /// time-stretched interleaved frames into `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }
        if self.is_passthrough() {
            out.extend_from_slice(input);
            return;
        }

        let ch = self.channels;
        let usable = input.len() - (input.len() % ch);
        if usable == 0 {
            return;
        }
        self.in_buf.extend_from_slice(&input[..usable]);

        let ana_hop = self.syn_hop as f64 * f64::from(self.rate);
        let max_needed_offset = self.window_frames + self.search_radius;

        while (self.in_pos.round() as usize) + max_needed_offset <= (self.in_buf.len() / ch) {
            let nominal = self.in_pos.round() as usize;
            let best_start = if !self.has_prev {
                nominal
            } else {
                self.find_best_offset(nominal)
            };

            let start_out_idx = out.len();
            out.resize(start_out_idx + self.syn_hop * ch, 0.0);

            if !self.has_prev {
                // First frame: copy first half directly (no fade-in needed from silence if at track start)
                for f in 0..self.syn_hop {
                    let in_base = (best_start + f) * ch;
                    let out_base = start_out_idx + f * ch;
                    out[out_base..(out_base + ch)]
                        .copy_from_slice(&self.in_buf[in_base..(in_base + ch)]);
                }
                self.has_prev = true;
            } else {
                // Overlap-add first half of current window with `prev_tail` (second half of previous window)
                for f in 0..self.syn_hop {
                    let w_in = self.hann[f];
                    let w_prev = self.hann[self.syn_hop + f];
                    let norm = (w_in + w_prev).max(1e-6);
                    let in_base = (best_start + f) * ch;
                    let tail_base = f * ch;
                    let out_base = start_out_idx + f * ch;
                    for c in 0..ch {
                        let s = (self.prev_tail[tail_base + c] * w_prev
                            + self.in_buf[in_base + c] * w_in)
                            / norm;
                        out[out_base + c] = s.clamp(-1.0, 1.0);
                    }
                }
            }

            // Store second half of current window into `prev_tail`
            for f in 0..self.syn_hop {
                let in_base = (best_start + self.syn_hop + f) * ch;
                let tail_base = f * ch;
                for c in 0..ch {
                    self.prev_tail[tail_base + c] = self.in_buf[in_base + c];
                }
            }

            self.in_pos += ana_hop;

            // Periodically drain consumed prefix from `in_buf`
            let min_keep = self.search_radius;
            let pos_floor = self.in_pos.floor() as usize;
            if pos_floor > min_keep + 2048 {
                let drain_frames = pos_floor - min_keep;
                self.in_buf.drain(..drain_frames * ch);
                self.in_pos -= drain_frames as f64;
            }
        }
    }

    /// Flush any remaining buffered samples at EOF.
    pub fn flush(&mut self, out: &mut Vec<f32>) {
        if self.is_passthrough() {
            return;
        }
        if self.has_prev {
            out.extend_from_slice(&self.prev_tail);
            self.has_prev = false;
        }
        let ch = self.channels;
        let pos = (self.in_pos.round() as usize).min(self.in_buf.len() / ch);
        if pos * ch < self.in_buf.len() {
            out.extend_from_slice(&self.in_buf[pos * ch..]);
        }
        self.in_buf.clear();
        self.in_pos = 0.0;
    }

    fn find_best_offset(&self, nominal: usize) -> usize {
        let ch = self.channels;
        let available = self.in_buf.len() / ch;
        let min_start = nominal.saturating_sub(self.search_radius);
        let max_start = (nominal + self.search_radius)
            .min(available.saturating_sub(self.window_frames));

        if min_start >= max_start {
            return nominal.min(available.saturating_sub(self.window_frames));
        }

        // Stepped normalized cross-correlation over the overlap region (`syn_hop` frames)
        // Step by 4 frames to keep CPU usage tiny while preserving phase alignment.
        let corr_step = 4;
        let mut best_offset = nominal.clamp(min_start, max_start);
        let mut best_score = f32::NEG_INFINITY;

        for candidate in (min_start..=max_start).step_by(2) {
            let mut dot = 0.0_f32;
            let mut norm_a = 0.0_f32;
            let mut norm_b = 0.0_f32;
            for f in (0..self.syn_hop).step_by(corr_step) {
                let a = self.prev_tail[f * ch];
                let b = self.in_buf[(candidate + f) * ch];
                dot += a * b;
                norm_a += a * a;
                norm_b += b * b;
            }
            let denom = (norm_a * norm_b).sqrt();
            let score = if denom > 1e-8 { dot / denom } else { 0.0 };
            if score > best_score {
                best_score = score;
                best_offset = candidate;
            }
        }
        best_offset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gen_sine(sample_rate: u32, freq_hz: f32, secs: f32, channels: usize) -> Vec<f32> {
        let frames = (sample_rate as f32 * secs) as usize;
        let mut out = Vec::with_capacity(frames * channels);
        for f in 0..frames {
            let s = (TAU * freq_hz * (f as f32 / sample_rate as f32)).sin() * 0.5;
            for _ in 0..channels {
                out.push(s);
            }
        }
        out
    }

    fn estimate_freq_zero_crossing(samples: &[f32], channels: usize, sample_rate: u32) -> f32 {
        let mut crossings = 0usize;
        let frames = samples.len() / channels;
        let skip = frames / 6;
        let end = frames - skip;
        for f in (skip + 1)..end {
            let prev = samples[(f - 1) * channels];
            let curr = samples[f * channels];
            if prev <= 0.0 && curr > 0.0 {
                crossings += 1;
            }
        }
        let duration = (end - skip) as f32 / sample_rate as f32;
        crossings as f32 / duration
    }

    #[test]
    fn test_wsola_passthrough_at_1x() {
        let input = gen_sine(48000, 440.0, 0.5, 2);
        let mut ts = WsolaTimeStretcher::new(48000, 2);
        ts.set_rate(1.0);
        assert!(ts.is_passthrough());
        let mut out = Vec::new();
        ts.process(&input, &mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn test_wsola_ratio_and_pitch_preservation() {
        let sr = 48000;
        let input = gen_sine(sr, 440.0, 1.5, 2);
        let in_frames = input.len() / 2;

        // 1.5x speed -> ~0.667x output frames, pitch stays ~440 Hz
        let mut fast = WsolaTimeStretcher::new(sr, 2);
        fast.set_rate(1.5);
        let mut out_fast = Vec::new();
        fast.process(&input, &mut out_fast);
        fast.flush(&mut out_fast);
        let fast_frames = out_fast.len() / 2;
        let fast_ratio = fast_frames as f32 / in_frames as f32;
        assert!(
            (fast_ratio - (1.0 / 1.5)).abs() < 0.08,
            "1.5x ratio={fast_ratio}"
        );
        assert!(out_fast.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        let fast_freq = estimate_freq_zero_crossing(&out_fast, 2, sr);
        assert!(
            (fast_freq - 440.0).abs() < 25.0,
            "1.5x pitch drifted to {fast_freq} Hz"
        );

        // 0.75x speed -> ~1.333x output frames, pitch stays ~440 Hz
        let mut slow = WsolaTimeStretcher::new(sr, 2);
        slow.set_rate(0.75);
        let mut out_slow = Vec::new();
        slow.process(&input, &mut out_slow);
        slow.flush(&mut out_slow);
        let slow_frames = out_slow.len() / 2;
        let slow_ratio = slow_frames as f32 / in_frames as f32;
        assert!(
            (slow_ratio - (1.0 / 0.75)).abs() < 0.08,
            "0.75x ratio={slow_ratio}"
        );
        assert!(out_slow.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        let slow_freq = estimate_freq_zero_crossing(&out_slow, 2, sr);
        assert!(
            (slow_freq - 440.0).abs() < 25.0,
            "0.75x pitch drifted to {slow_freq} Hz"
        );
    }

    #[test]
    fn test_wsola_extreme_rates_05x_and_20x() {
        let sr = 44100;
        let input = gen_sine(sr, 330.0, 0.8, 2);
        let in_frames = input.len() / 2;

        let mut slow = WsolaTimeStretcher::new(sr, 2);
        slow.set_rate(0.5);
        let mut out_slow = Vec::new();
        slow.process(&input, &mut out_slow);
        slow.flush(&mut out_slow);
        assert!(out_slow.len() / 2 > (in_frames as f32 * 1.7) as usize);
        assert!(out_slow.iter().all(|s| s.is_finite()));

        let mut fast = WsolaTimeStretcher::new(sr, 2);
        fast.set_rate(2.0);
        let mut out_fast = Vec::new();
        fast.process(&input, &mut out_fast);
        fast.flush(&mut out_fast);
        assert!(out_fast.len() / 2 < (in_frames as f32 * 0.65) as usize);
        assert!(out_fast.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn test_wsola_dynamic_rate_change_reset_and_mono() {
        let sr = 48000;
        let input = gen_sine(sr, 440.0, 0.4, 1);
        let mut ts = WsolaTimeStretcher::new(sr, 1);
        ts.set_rate(1.25);
        let mut out = Vec::new();
        ts.process(&input[..input.len() / 2], &mut out);
        ts.set_rate(0.8);
        ts.process(&input[input.len() / 2..], &mut out);
        ts.flush(&mut out);
        assert!(!out.is_empty());
        assert!(out.iter().all(|s| s.is_finite()));

        ts.reset();
        let mut out_after_reset = Vec::new();
        ts.flush(&mut out_after_reset);
        assert!(out_after_reset.is_empty());
    }

    #[test]
    fn test_wsola_rate_clamping() {
        let mut ts = WsolaTimeStretcher::new(48000, 2);
        ts.set_rate(0.1);
        assert!((ts.rate - 0.5).abs() < f32::EPSILON);
        ts.set_rate(5.0);
        assert!((ts.rate - 2.0).abs() < f32::EPSILON);
    }
}
