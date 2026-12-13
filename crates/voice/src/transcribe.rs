use std::{fmt, path::Path, sync::Once};

use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

#[derive(Debug)]
pub enum VoiceError {
    Model(String),
    Download(String),
    Transcribe(String),
    NoMicrophone,
    Capture(String),
}

impl fmt::Display for VoiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(e) => write!(f, "Could not load the voice model: {e}"),
            Self::Download(e) => write!(f, "Could not download the speech model: {e}"),
            Self::Transcribe(e) => write!(f, "Could not transcribe the recording: {e}"),
            Self::NoMicrophone => write!(f, "No microphone found"),
            Self::Capture(e) => write!(f, "Could not record: {e}"),
        }
    }
}

impl std::error::Error for VoiceError {}

pub(crate) fn clean_transcript<'a>(segments: impl IntoIterator<Item = &'a str>) -> String {
    let kept: Vec<&str> = segments
        .into_iter()
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && !(s.starts_with('[') && s.ends_with(']'))
                && !(s.starts_with('(') && s.ends_with(')'))
        })
        .collect();
    kept.join(" ")
}

pub(crate) fn load(model: &Path) -> Result<WhisperState, VoiceError> {
    if crate::model::model_path().is_some_and(|p| p == model) && !crate::model::verify_model(model)
    {
        return Err(VoiceError::Model(
            "speech model failed verification; please re-download it".into(),
        ));
    }
    static HOOKS: Once = Once::new();
    HOOKS.call_once(whisper_rs::install_logging_hooks);
    let mut params = WhisperContextParameters::default();
    params.flash_attn(true);
    let ctx = WhisperContext::new_with_params(model, params)
        .map_err(|e| VoiceError::Model(e.to_string()))?;
    ctx.create_state().map_err(|e| VoiceError::Transcribe(e.to_string()))
}

/// `careful` decodes with beam search, for text that is kept; live previews go greedy.
pub(crate) fn transcribe(
    state: &mut WhisperState,
    samples: &[f32],
    prompt: &str,
    careful: bool,
) -> Result<String, VoiceError> {
    let strategy = if careful {
        SamplingStrategy::BeamSearch { beam_size: 5, patience: -1. }
    } else {
        SamplingStrategy::Greedy { best_of: 1 }
    };
    let mut params = FullParams::new(strategy);
    params.set_language(Some("en"));
    // each pass gets its context from the prompt, not from the previous pass on this state
    params.set_no_context(true);
    params.set_initial_prompt(&prompt.replace('\0', ""));
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    params.set_n_threads(threads as i32);
    state.full(params, samples).map_err(|e| VoiceError::Transcribe(e.to_string()))?;
    let texts: Vec<String> = (0..state.full_n_segments())
        .filter_map(|i| state.get_segment(i))
        .map(|s| s.to_str_lossy().map(|t| t.into_owned()))
        .collect::<Result<_, _>>()
        .map_err(|e| VoiceError::Transcribe(e.to_string()))?;
    Ok(clean_transcript(texts.iter().map(String::as_str)))
}

#[cfg(test)]
#[path = "../tests/unit/transcribe.rs"]
mod tests;
