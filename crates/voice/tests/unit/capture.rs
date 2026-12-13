use super::*;
use cpal::ErrorKind;

#[test]
fn only_errors_that_end_the_stream_are_fatal() {
    for kind in [ErrorKind::Xrun, ErrorKind::DeviceChanged, ErrorKind::RealtimeDenied] {
        assert!(!fatal(kind), "{kind:?}");
    }
    for kind in [
        ErrorKind::DeviceNotAvailable,
        ErrorKind::StreamInvalidated,
        ErrorKind::PermissionDenied,
        ErrorKind::BackendError,
        ErrorKind::Other,
    ] {
        assert!(fatal(kind), "{kind:?}");
    }
}

#[test]
fn draining_in_pieces_matches_converting_all_at_once() {
    for (rate, channels) in [(48_000, 2), (44_100, 1), (16_000, 1)] {
        let frames = rate as usize * 3 / 2;
        let raw: Vec<f32> = (0..frames * channels).map(|i| ((i % 97) as f32 - 48.) / 97.).collect();
        let samples = Arc::new(Mutex::new(Vec::new()));
        let tap = Tap { samples: samples.clone(), channels: channels as u16, rate };
        let mut pieces = Vec::new();
        for chunk in raw.chunks(1_237) {
            samples.guard().extend_from_slice(chunk);
            pieces.extend(tap.drain());
        }
        assert_eq!(pieces, to_speech_rate(&raw, channels as u16, rate), "{rate} Hz");
    }
}
