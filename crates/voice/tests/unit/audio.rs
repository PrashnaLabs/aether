use super::*;

#[test]
fn stereo_48k_becomes_mono_16k() {
    let stereo: Vec<f32> = [0.5, -0.5].repeat(48_000);
    let out = to_speech_rate(&stereo, 2, 48_000);
    assert_eq!(out.len(), 16_000);
    assert!(out.iter().all(|s| s.abs() < 1e-6), "channels average out");
    assert_eq!(to_speech_rate(&[0.25; 16_000], 1, 16_000), vec![0.25; 16_000]);
    assert!(to_speech_rate(&[], 2, 44_100).is_empty());
}

#[test]
fn heard_tells_a_dead_mic_from_a_quiet_room_from_speech() {
    assert_eq!(heard(&[0.; 16_000]), Heard::Muted);
    assert_eq!(heard(&[]), Heard::Muted);
    assert_eq!(heard(&[0.0005; 16_000]), Heard::Silence);
    assert_eq!(heard(&[0.1; 16_000]), Heard::Speech);
}

#[test]
fn a_moment_of_speech_in_a_long_recording_is_speech() {
    let burst = |level: f32| {
        let mut clip = vec![0.; 160_000];
        clip[78_400..81_600].fill(level);
        clip
    };
    assert_eq!(heard(&burst(0.1)), Heard::Speech);
    assert_eq!(heard(&burst(0.01)), Heard::Speech);
    assert_eq!(heard(&[vec![0.; 16_000], vec![0.005; 800]].concat()), Heard::Speech);
    assert_eq!(heard(&burst(0.001)), Heard::Silence);
}

fn speech_then_quiet(speech_s: f32, quiet_s: f32) -> Vec<f32> {
    let n = |s: f32| (s * 16_000.) as usize;
    [vec![0.1; n(speech_s)], vec![0.001; n(quiet_s)]].concat()
}

#[test]
fn a_pause_after_speech_is_where_the_audio_splits() {
    let quiet = quiet_level(0.1);
    let clip = speech_then_quiet(2., 0.6);
    let at = cut(&clip, quiet).expect("a half-second pause ends the phrase");
    assert!(at > 32_000 && at < clip.len(), "inside the pause, after the speech: {at}");
    assert_eq!(cut(&speech_then_quiet(2., 0.3), quiet), None, "a breath is not a pause");
    assert_eq!(cut(&[0.1; 48_000], quiet), None, "still talking");
    let later = [speech_then_quiet(1., 0.6), speech_then_quiet(1., 0.6)].concat();
    assert!(cut(&later, quiet).unwrap() > 16_000 * 2, "the latest pause wins");
}

#[test]
fn talking_without_a_pause_is_cut_before_it_outgrows_whisper() {
    let mut long = vec![0.1; 21 * 16_000];
    long[15 * 16_000..15 * 16_000 + 1_600].fill(0.03);
    let at = cut(&long, quiet_level(0.1)).unwrap();
    assert_eq!(at / 1_600, 150, "at the quietest moment of the second half");
}

#[test]
fn quiet_is_measured_against_the_speaker() {
    assert!(!has_speech(&[0.001; 16_000], quiet_level(0.1)), "room noise");
    assert!(has_speech(&[0.004; 16_000], quiet_level(0.004)), "a soft voice still counts");
    assert!(has_speech(&[0.03; 16_000], quiet_level(0.9)), "one loud cough can't mute speech");
}
