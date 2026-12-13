use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use aether_core::MutexExt;

use crate::audio::{Heard, cut, has_speech, heard, loudness, quiet_level};
use crate::capture::{Recording, Tap};
use crate::transcribe::{VoiceError, load, transcribe};

/// How often the live text catches up with the mic.
const STEP: Duration = Duration::from_millis(400);
/// Kept words passed back to whisper as context, in characters.
const CONTEXT: usize = 200;

#[derive(Debug)]
pub struct Transcript {
    pub text: String,
    pub heard: Heard,
}

/// Dictation that transcribes while you speak. Each finished phrase is transcribed as
/// soon as you pause, so stopping only has to wait for the words after the last pause.
pub struct Dictation {
    recording: Option<Recording>,
    live: Arc<Mutex<String>>,
    finish: Option<mpsc::Sender<()>>,
    worker: Option<JoinHandle<Result<Transcript, VoiceError>>>,
}

impl Dictation {
    /// Opens the mic and loads the model while the speaker starts talking. `hint` is
    /// words the speech is likely to use, such as the project's name.
    pub fn start(model: PathBuf, hint: String) -> Result<Self, VoiceError> {
        let recording = Recording::start()?;
        let tap = recording.tap();
        let live = Arc::new(Mutex::new(String::new()));
        let (finish, finished) = mpsc::channel();
        let shown = live.clone();
        let worker = std::thread::spawn(move || listen(&tap, &model, &hint, &shown, &finished));
        Ok(Self { recording: Some(recording), live, finish: Some(finish), worker: Some(worker) })
    }

    /// The words so far; the last phrase may still change.
    pub fn live_text(&self) -> String {
        self.live.guard().clone()
    }

    pub fn failure(&self) -> Option<String> {
        self.recording.as_ref().and_then(Recording::failure)
    }

    /// The transcriber stopped on its own, with an error `finish` returns.
    pub fn ended(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Releases the mic and waits for the last words. Blocks: run it off the UI thread.
    pub fn finish(mut self) -> Result<Transcript, VoiceError> {
        // stopping the stream first means the last drain has every sample
        self.recording.take();
        if let Some(finish) = self.finish.take() {
            finish.send(()).ok();
        }
        let worker = self.worker.take().ok_or_else(gone)?;
        worker.join().unwrap_or_else(|_| Err(gone()))
    }
}

impl Drop for Dictation {
    fn drop(&mut self) {
        // cancelled: the mic stops now; the worker sees the hang-up after its current pass
        self.recording.take();
        self.finish.take();
    }
}

fn gone() -> VoiceError {
    VoiceError::Transcribe("the transcriber stopped".into())
}

fn listen(
    tap: &Tap,
    model: &std::path::Path,
    hint: &str,
    live: &Mutex<String>,
    finish: &mpsc::Receiver<()>,
) -> Result<Transcript, VoiceError> {
    let mut whisper = load(model)?;
    let mut audio: Vec<f32> = Vec::new();
    let (mut heard_so_far, mut loudest) = (Heard::Muted, 0f32);
    let mut kept = String::new();
    // the live guess at the words since the last pause, and how much audio it covers
    let (mut guess, mut guessed) = (String::new(), 0);
    loop {
        let finishing = match finish.recv_timeout(STEP) {
            Ok(()) => true,
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => {
                return Ok(Transcript { text: String::new(), heard: heard_so_far });
            }
        };
        let fresh = tap.drain();
        heard_so_far = heard_so_far.max(heard(&fresh));
        loudest = loudest.max(loudness(&fresh));
        audio.extend(fresh);
        let quiet = quiet_level(loudest);
        if finishing {
            if has_speech(&audio, quiet) {
                let text = transcribe(&mut whisper, &audio, &prompt(hint, &kept), true)?;
                append(&mut kept, &text);
            }
            return Ok(Transcript { text: kept, heard: heard_so_far });
        }
        if let Some(at) = cut(&audio, quiet) {
            if has_speech(&audio[..at], quiet) {
                let text = transcribe(&mut whisper, &audio[..at], &prompt(hint, &kept), true)?;
                append(&mut kept, &text);
            }
            audio.drain(..at);
            (guess, guessed) = (String::new(), 0);
        }
        if has_speech(&audio[guessed..], quiet) {
            guess = transcribe(&mut whisper, &audio, &prompt(hint, &kept), false)?;
            guessed = audio.len();
        }
        let mut shown = kept.clone();
        append(&mut shown, &guess);
        *live.guard() = shown;
    }
}

fn append(text: &mut String, more: &str) {
    if !text.is_empty() && !more.is_empty() {
        text.push(' ');
    }
    text.push_str(more);
}

/// Whisper reads the prompt as the text before the audio: hint words first, then the
/// latest kept words so the next phrase continues them.
pub(crate) fn prompt(hint: &str, kept: &str) -> String {
    let skip = kept.chars().count().saturating_sub(CONTEXT);
    let recent: String = kept.chars().skip(skip).collect();
    let mut prompt = hint.trim().to_string();
    append(&mut prompt, &recent);
    prompt
}

#[cfg(test)]
#[path = "../tests/unit/live.rs"]
mod tests;
