use super::*;

#[test]
fn the_prompt_is_the_hint_then_the_latest_words() {
    assert_eq!(prompt(" Aether ", ""), "Aether");
    assert_eq!(prompt("", "fix the bug"), "fix the bug");
    assert_eq!(prompt("Aether.", "fix the bug"), "Aether. fix the bug");
    let long = "word ".repeat(100);
    let p = prompt("Aether.", &long);
    assert!(p.starts_with("Aether.") && p.chars().count() <= "Aether. ".len() + CONTEXT);
}

#[test]
#[ignore = "needs the model at AETHER_VOICE_MODEL; macOS for say and afconvert"]
#[cfg(target_os = "macos")]
fn speech_is_transcribed_while_it_is_spoken() {
    use std::process::Command;
    use std::time::Instant;

    let dir = std::env::temp_dir().join("aether-voice-live");
    std::fs::create_dir_all(&dir).unwrap();
    let speak = |text: &str, name: &str| -> Vec<f32> {
        let (aiff, wav) = (dir.join(format!("{name}.aiff")), dir.join(format!("{name}.wav")));
        assert!(Command::new("say").arg("-o").arg(&aiff).arg(text).status().unwrap().success());
        let ok = Command::new("afconvert")
            .args(["-f", "WAVE", "-d", "LEF32@16000", "-c", "1"])
            .arg(&aiff)
            .arg(&wav)
            .status()
            .unwrap()
            .success();
        assert!(ok, "afconvert failed");
        hound::WavReader::open(&wav).unwrap().samples::<f32>().map(Result::unwrap).collect()
    };
    let first = speak("Open the Aether settings page and turn on dictation.", "a");
    let second = speak("Then rebuild the voice crate with cargo.", "b");
    let clip = [first, vec![0.; 16_000], second, vec![0.; 8_000]].concat();

    let model = std::env::var("AETHER_VOICE_MODEL").expect("set AETHER_VOICE_MODEL");
    let samples = Arc::new(Mutex::new(Vec::new()));
    let tap = Tap::for_test(samples.clone());
    let live = Arc::new(Mutex::new(String::new()));
    let (finish, finished) = mpsc::channel();
    let shown = live.clone();
    let worker = std::thread::spawn(move || {
        listen(&tap, std::path::Path::new(&model), "Aether.", &shown, &finished)
    });
    let mut seen_live = false;
    for chunk in clip.chunks(1_600) {
        samples.guard().extend_from_slice(chunk);
        std::thread::sleep(Duration::from_millis(100));
        seen_live |= !live.guard().is_empty();
    }
    let stopped = Instant::now();
    finish.send(()).unwrap();
    let transcript = worker.join().unwrap().unwrap();
    let waited = stopped.elapsed();
    std::fs::remove_dir_all(dir).ok();
    eprintln!("final text {waited:?} after stopping: {}", transcript.text);
    assert!(seen_live, "text showed up while speaking");
    assert_eq!(transcript.heard, Heard::Speech);
    let text = transcript.text.to_lowercase();
    for word in ["settings", "dictation", "rebuild", "cargo"] {
        assert!(text.contains(word), "missing {word}: {text}");
    }
}

#[test]
fn a_model_that_will_not_load_ends_the_session_with_its_error() {
    let file =
        std::env::temp_dir().join(format!("aether-voice-live-bad-{}.bin", std::process::id()));
    std::fs::write(&file, b"not a model").unwrap();
    let tap = Tap::for_test(Arc::new(Mutex::new(Vec::new())));
    let (_finish, finished) = mpsc::channel();
    let result = listen(&tap, &file, "", &Mutex::new(String::new()), &finished);
    std::fs::remove_file(file).unwrap();
    assert!(matches!(result, Err(VoiceError::Model(_))), "{result:?}");
}
