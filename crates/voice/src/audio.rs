pub(crate) const SAMPLE_RATE: u32 = 16_000;
const SILENCE_RMS: f32 = 0.002;
const RMS_WINDOW: usize = 1_600;
/// Quiet windows in a row that end a phrase: half a second.
const PAUSE: usize = 5;
/// Speech with no pause this long is cut anyway, so one pass never outgrows whisper's window.
const LONGEST: usize = 20 * SAMPLE_RATE as usize;

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
pub enum Heard {
    Muted,
    Silence,
    Speech,
}

pub(crate) fn to_speech_rate(samples: &[f32], channels: u16, rate: u32) -> Vec<f32> {
    let mono: Vec<f32> = samples
        .chunks_exact(channels.max(1) as usize)
        .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
        .collect();
    let out_len = (mono.len() as u64 * SAMPLE_RATE as u64 / rate.max(1) as u64) as usize;
    // ponytail: box average, no real low-pass; use rubato if accuracy suffers
    (0..out_len)
        .map(|i| {
            let start = i * mono.len() / out_len;
            let end = ((i + 1) * mono.len() / out_len).max(start + 1);
            let slot = &mono[start..end];
            slot.iter().sum::<f32>() / slot.len() as f32
        })
        .collect()
}

fn rms(window: &[f32]) -> f32 {
    (window.iter().map(|s| s * s).sum::<f32>() / window.len() as f32).sqrt()
}

/// RMS of the loudest tenth of a second.
pub(crate) fn loudness(samples: &[f32]) -> f32 {
    samples.chunks(RMS_WINDOW).map(rms).fold(0f32, f32::max)
}

pub(crate) fn heard(samples: &[f32]) -> Heard {
    let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
    if peak == 0. {
        return Heard::Muted;
    }
    if loudness(samples) < SILENCE_RMS { Heard::Silence } else { Heard::Speech }
}

/// Below this a window counts as a gap between words, given the loudest window so far.
// ponytail: energy gate relative to the speaker; Silero VAD if noisy rooms fool it
pub(crate) fn quiet_level(loudest: f32) -> f32 {
    (loudest * 0.1).clamp(SILENCE_RMS, 0.02)
}

pub(crate) fn has_speech(samples: &[f32], quiet: f32) -> bool {
    samples.chunks(RMS_WINDOW).any(|w| rms(w) >= quiet)
}

/// Where the audio can be split without cutting a word: inside the latest pause that
/// follows speech, or at the quietest moment of a long stretch with no pause.
pub(crate) fn cut(samples: &[f32], quiet: f32) -> Option<usize> {
    let levels: Vec<f32> = samples.as_chunks::<RMS_WINDOW>().0.iter().map(|w| rms(w)).collect();
    let mut run = 0;
    for (i, level) in levels.iter().enumerate().rev() {
        if *level < quiet {
            run += 1;
            continue;
        }
        if run >= PAUSE {
            return Some((i + 1 + run / 2) * RMS_WINDOW);
        }
        run = 0;
    }
    (samples.len() >= LONGEST).then(|| {
        let half = levels.len() / 2;
        let quietest =
            (half..levels.len()).min_by(|&a, &b| levels[a].total_cmp(&levels[b])).unwrap_or(half);
        quietest * RMS_WINDOW + RMS_WINDOW / 2
    })
}

#[cfg(test)]
#[path = "../tests/unit/audio.rs"]
mod tests;
