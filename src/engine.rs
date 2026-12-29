use crate::config::LanguageMode;
use crate::models::model_path;
use std::path::Path;
use std::sync::Arc;
use tinyasr::{Event, Models, Options, Session, Transcription, Vad, VadState, Word, SAMPLE_RATE};

pub const CANDIDATE_LANGS: &[&str] = &["en", "hi", "mr"];

/// Confidence schedule from tinyasr's web demo (speech seconds, min probability).
pub const LID_AT: &[(f32, f32)] = &[(1.0, 0.85), (2.0, 0.75), (5.0, 0.60), (10.0, 0.60), (20.0, 0.60)];
/// Minimum confidence to switch away from the previously remembered language on an unsure short clip.
pub const LID_MOVE: f32 = 0.40;

pub struct AsrEngine {
    en_model: Models,
    hi_mr_model: Models,
    lid: tinyasr::lid::Model,
    vad: Vad,
}

impl std::fmt::Debug for AsrEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AsrEngine").finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct TranscriptResult {
    pub lang: String,
    pub text: String,
    pub confidence: Option<f32>,
    pub duration_sec: f32,
}

impl AsrEngine {
    pub fn load(threads: usize, use_paragraphs: bool) -> Result<Arc<Self>, String> {
        let en_path = model_path("en-ru-uk.tzf");
        let hi_mr_path = model_path("hi-mr-ur.tzf");
        let vad_path = model_path("silero_vad.onnx");
        let lid_path = model_path("tinylid.bin");
        let para_path = model_path("tinypar.tpar");

        let vad_bytes = std::fs::read(&vad_path)
            .map_err(|e| format!("Failed to read {}: {e}", vad_path.display()))?;
        let vad = Vad::from_onnx(&vad_bytes)
            .map_err(|e| format!("Failed to load Silero VAD: {e}"))?;

        let mut en_model = Models::load_file(&en_path, &vad_path)
            .map_err(|e| format!("Failed to load English model ({}): {e}", en_path.display()))?;
        let mut hi_mr_model = Models::load_file(&hi_mr_path, &vad_path)
            .map_err(|e| format!("Failed to load Hindi/Marathi model ({}): {e}", hi_mr_path.display()))?;

        let threads = threads.max(1);
        en_model.set_threads(threads);
        hi_mr_model.set_threads(threads);

        if use_paragraphs && para_path.exists() {
            let _ = en_model.set_para_file(Some(&para_path));
            let _ = hi_mr_model.set_para_file(Some(&para_path));
        }

        let mut lid = tinyasr::lid::Model::from_file(&lid_path)
            .map_err(|e| format!("Failed to load tinylid ({}): {e}", lid_path.display()))?;
        lid.set_threads(threads);
        lid.set_vad(&vad_bytes)
            .map_err(|e| format!("Failed to bind VAD to tinylid: {e}"))?;

        Ok(Arc::new(Self {
            en_model,
            hi_mr_model,
            lid,
            vad,
        }))
    }

    pub fn model_for(&self, lang: &str) -> &Models {
        match normalize_lang(lang) {
            "hi" | "mr" => &self.hi_mr_model,
            _ => &self.en_model,
        }
    }

    pub fn new_vad_state(&self) -> VadState {
        VadState::new()
    }

    pub fn vad_chunk(&self, state: &mut VadState, samples_512: &[f32]) -> f32 {
        self.vad.chunk(state, samples_512)
    }

    /// Detects which of en / hi / mr is spoken in `pcm` (16 kHz mono f32).
    pub fn detect_language(&self, pcm: &[f32]) -> Option<(String, f32)> {
        if pcm.len() < (SAMPLE_RATE as usize) / 4 {
            return None;
        }
        let (lang, prob) = self.lid.detect(pcm, CANDIDATE_LANGS)?;
        let norm = normalize_lang(&lang).to_string();
        Some((norm, prob))
    }

    /// Full-context transcription of a finished 16 kHz mono buffer.
    pub fn transcribe_pcm(
        &self,
        pcm: &[f32],
        mode: LanguageMode,
        fallback_lang: &str,
        beam: usize,
        context_bias: &str,
    ) -> Result<TranscriptResult, String> {
        let duration_sec = pcm.len() as f32 / SAMPLE_RATE as f32;
        if pcm.is_empty() {
            return Ok(TranscriptResult {
                lang: match mode {
                    LanguageMode::Auto => normalize_lang(fallback_lang).to_string(),
                    m => m.as_str().to_string(),
                },
                text: String::new(),
                confidence: None,
                duration_sec: 0.0,
            });
        }

        let (lang, confidence) = match mode {
            LanguageMode::En => ("en".to_string(), None),
            LanguageMode::Mr => ("mr".to_string(), None),
            LanguageMode::Hi => ("hi".to_string(), None),
            LanguageMode::Auto => match self.detect_language(pcm) {
                Some((l, p)) if p >= LID_MOVE => (l, Some(p)),
                Some((l, p)) => {
                    let fb = normalize_lang(fallback_lang);
                    if fb == l || pcm.len() >= (SAMPLE_RATE as usize) * 2 {
                        (l, Some(p))
                    } else {
                        (fb.to_string(), Some(p))
                    }
                }
                None => (normalize_lang(fallback_lang).to_string(), None),
            },
        };

        let text = self.run_full_pass(pcm, &lang, beam, context_bias)?;
        Ok(TranscriptResult {
            lang,
            text,
            confidence,
            duration_sec,
        })
    }

    pub fn run_full_pass(
        &self,
        pcm: &[f32],
        lang: &str,
        beam: usize,
        context_bias: &str,
    ) -> Result<String, String> {
        let lang = normalize_lang(lang);
        let model = self.model_for(lang);
        let mut tr = Transcription::new(model, lang, beam)?;
        if !context_bias.trim().is_empty() {
            tr.set_context(&[(context_bias.trim(), 1.0)], tinyasr::DEFAULT_CONTEXT_SCORE);
        }

        // Feed in 0.5 s chunks.
        let chunk = (SAMPLE_RATE as usize) / 2;
        for slice in pcm.chunks(chunk) {
            tr.push(slice);
        }
        tr.finish();

        let words: Vec<Word> = tr.flatten().collect();
        let text = format_words(&words);
        Ok(text)
    }

    /// Creates a streaming session for live preview while speaking.
    pub fn start_session<'a>(
        &'a self,
        lang: &str,
        beam: usize,
        context_bias: &str,
    ) -> Result<Session<'a>, String> {
        let lang = normalize_lang(lang);
        let model = self.model_for(lang);
        let opt = Options {
            clock: None,
            decode_rtf: 0.12,
            beam: beam.clamp(1, 8),
            low_cpu: false,
        };
        let mut session = Session::new(model, lang, opt)?;
        if !context_bias.trim().is_empty() {
            session.set_context(&[(context_bias.trim(), 1.0)], tinyasr::DEFAULT_CONTEXT_SCORE);
        }
        Ok(session)
    }
}

pub fn normalize_lang(lang: &str) -> &'static str {
    let lower = lang.trim().to_ascii_lowercase();
    if lower.starts_with("hi") {
        "hi"
    } else if lower.starts_with("mr") {
        "mr"
    } else {
        "en"
    }
}

pub fn format_words(words: &[Word]) -> String {
    let mut out = String::new();
    for (i, w) in words.iter().enumerate() {
        let t = w.text.as_str();
        if t.is_empty() {
            continue;
        }
        if t == "\n" || t == "\n\n" {
            let trimmed_len = out.trim_end_matches(' ').len();
            out.truncate(trimmed_len);
            if !out.is_empty() {
                out.push_str(t);
            }
            continue;
        }
        if i > 0 && !w.join && !out.is_empty() && !out.ends_with('\n') && !out.ends_with(' ') {
            out.push(' ');
        }
        out.push_str(t);
    }
    out.trim().to_string()
}

pub fn apply_session_events(committed: &mut Vec<Word>, partial: &mut Vec<Word>, events: Vec<Event>) {
    for ev in events {
        match ev {
            Event::Commit(ws) => {
                committed.extend(ws);
                partial.clear();
            }
            Event::Replace(ws) => {
                *committed = ws;
                partial.clear();
            }
            Event::Partial { open, tail } => {
                partial.clear();
                partial.extend(open);
                partial.extend(tail);
            }
            Event::Eou { .. } => {}
        }
    }
}

/// Reads a WAV file (int16/int24/int32/float32, any channel count / sample rate) to mono 16 kHz f32.
pub fn read_wav_16k_mono(path: &Path) -> Result<Vec<f32>, String> {
    let mut reader = hound::WavReader::open(path)
        .map_err(|e| format!("Failed to open WAV {}: {e}", path.display()))?;
    let spec = reader.spec();
    let channels = spec.channels.max(1) as usize;

    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .map(|s| s.unwrap_or(0.0).clamp(-1.0, 1.0))
            .collect(),
        hound::SampleFormat::Int => {
            let max_val = ((1i64 << (spec.bits_per_sample.saturating_sub(1))) - 1).max(1) as f32;
            reader
                .samples::<i32>()
                .map(|s| (s.unwrap_or(0) as f32 / max_val).clamp(-1.0, 1.0))
                .collect()
        }
    };

    let mut mono = Vec::with_capacity(raw.len() / channels + 1);
    for frame in raw.chunks(channels) {
        let sum: f32 = frame.iter().copied().sum();
        mono.push(sum / frame.len() as f32);
    }

    if spec.sample_rate == SAMPLE_RATE {
        Ok(mono)
    } else {
        Ok(resample_linear(&mono, spec.sample_rate, SAMPLE_RATE))
    }
}

pub fn resample_linear(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if input.is_empty() || from_rate == 0 || to_rate == 0 {
        return Vec::new();
    }
    if from_rate == to_rate {
        return input.to_vec();
    }
    let ratio = from_rate as f64 / to_rate as f64;
    let out_len = ((input.len() as f64) / ratio).round() as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = i as f64 * ratio;
        let idx = src_pos.floor() as usize;
        let frac = (src_pos - idx as f64) as f32;
        let a = input[idx.min(input.len() - 1)];
        let b = input[(idx + 1).min(input.len() - 1)];
        out.push(a + (b - a) * frac);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_words() {
        let ws = vec![
            Word { text: "Hello,".into(), start: 0.0, end: 0.4, join: false },
            Word { text: "नमस्ते".into(), start: 0.4, end: 0.9, join: false },
            Word { text: "\n\n".into(), start: 0.9, end: 1.0, join: true },
            Word { text: "मराठी".into(), start: 1.0, end: 1.5, join: false },
        ];
        assert_eq!(format_words(&ws), "Hello, नमस्ते\n\nमराठी");
    }

    #[test]
    fn test_normalize_lang() {
        assert_eq!(normalize_lang("hi-Deva"), "hi");
        assert_eq!(normalize_lang("mr-Deva"), "mr");
        assert_eq!(normalize_lang("MR"), "mr");
        assert_eq!(normalize_lang("en-US"), "en");
    }
}
