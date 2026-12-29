use crate::config::models_dir;
use flate2::read::GzDecoder;
use serde::Serialize;
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub struct ModelSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub filename: &'static str,
    pub gz_name: &'static str,
    pub approx_mb: f32,
    pub required: bool,
}

pub const MODEL_SPECS: &[ModelSpec] = &[
    ModelSpec {
        id: "en",
        label: "English (en-ru-uk)",
        filename: "en-ru-uk.tzf",
        gz_name: "en-ru-uk.tzf.gz",
        approx_mb: 31.9,
        required: true,
    },
    ModelSpec {
        id: "hi-mr",
        label: "Hindi & Marathi (hi-mr-ur)",
        filename: "hi-mr-ur.tzf",
        gz_name: "hi-mr-ur.tzf.gz",
        approx_mb: 30.4,
        required: true,
    },
    ModelSpec {
        id: "vad",
        label: "Silero VAD",
        filename: "silero_vad.onnx",
        gz_name: "silero_vad.onnx.gz",
        approx_mb: 1.8,
        required: true,
    },
    ModelSpec {
        id: "lid",
        label: "Language ID (tinylid)",
        filename: "tinylid.bin",
        gz_name: "tinylid.bin.gz",
        approx_mb: 3.7,
        required: true,
    },
    ModelSpec {
        id: "para",
        label: "Paragraph Formatter (tinypar)",
        filename: "tinypar.tpar",
        gz_name: "tinypar.tpar.gz",
        approx_mb: 0.7,
        required: false,
    },
];

const GITHUB_RAW_BASE: &str = "https://raw.githubusercontent.com/dkaraush/tinyasr/main/models";
const HF_BASE: &str = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main";

#[derive(Debug, Clone, Serialize)]
pub struct ModelStatus {
    pub id: String,
    pub label: String,
    pub filename: String,
    pub approx_mb: f32,
    pub required: bool,
    pub present: bool,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadProgress {
    pub file_id: String,
    pub label: String,
    pub file_index: usize,
    pub total_files: usize,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub stage: String,
}

pub fn model_path(filename: &str) -> PathBuf {
    models_dir().join(filename)
}

pub fn status_all() -> Vec<ModelStatus> {
    MODEL_SPECS
        .iter()
        .map(|s| {
            let p = model_path(s.filename);
            let meta = fs::metadata(&p).ok();
            let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let present = size_bytes > 100_000;
            ModelStatus {
                id: s.id.to_string(),
                label: s.label.to_string(),
                filename: s.filename.to_string(),
                approx_mb: s.approx_mb,
                required: s.required,
                present,
                size_bytes,
            }
        })
        .collect()
}

pub fn all_required_present() -> bool {
    MODEL_SPECS
        .iter()
        .filter(|s| s.required)
        .all(|s| fs::metadata(model_path(s.filename)).map(|m| m.len() > 100_000).unwrap_or(false))
}

pub fn download_missing<F>(force: bool, mut on_progress: F) -> Result<(), String>
where
    F: FnMut(DownloadProgress),
{
    let dir = models_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create models dir {}: {e}", dir.display()))?;

    let queue: Vec<&ModelSpec> = MODEL_SPECS
        .iter()
        .filter(|s| {
            force
                || !fs::metadata(dir.join(s.filename))
                    .map(|m| m.len() > 100_000)
                    .unwrap_or(false)
        })
        .collect();

    if queue.is_empty() {
        return Ok(());
    }

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(120))
        .build();

    let total_files = queue.len();
    for (idx, spec) in queue.iter().enumerate() {
        let dest = dir.join(spec.filename);
        let gz_part = dir.join(format!("{}.part", spec.gz_name));
        let out_part = dir.join(format!("{}.part", spec.filename));

        let urls = [
            format!("{GITHUB_RAW_BASE}/{}", spec.gz_name),
            format!("{HF_BASE}/{}", spec.gz_name),
        ];

        let mut last_err = String::new();
        let mut ok = false;
        for url in &urls {
            match download_file(&agent, url, &gz_part, spec, idx + 1, total_files, &mut on_progress) {
                Ok(()) => {
                    ok = true;
                    break;
                }
                Err(e) => {
                    last_err = format!("{url}: {e}");
                    let _ = fs::remove_file(&gz_part);
                }
            }
        }

        if !ok {
            if !spec.required {
                // Optional model (tinypar) failure shouldn't block the app.
                continue;
            }
            return Err(format!("Failed to download {}: {last_err}", spec.label));
        }

        on_progress(DownloadProgress {
            file_id: spec.id.to_string(),
            label: spec.label.to_string(),
            file_index: idx + 1,
            total_files,
            downloaded_bytes: 0,
            total_bytes: None,
            stage: "decompressing".to_string(),
        });

        decompress_gzip(&gz_part, &out_part)
            .map_err(|e| format!("Failed to decompress {}: {e}", spec.gz_name))?;
        let _ = fs::remove_file(&gz_part);
        #[cfg(target_os = "windows")]
        if dest.exists() {
            let _ = fs::remove_file(&dest);
        }
        fs::rename(&out_part, &dest)
            .map_err(|e| format!("Failed to finalize {}: {e}", spec.filename))?;
    }

    Ok(())
}

fn download_file<F>(
    agent: &ureq::Agent,
    url: &str,
    dest: &Path,
    spec: &ModelSpec,
    file_index: usize,
    total_files: usize,
    on_progress: &mut F,
) -> Result<(), String>
where
    F: FnMut(DownloadProgress),
{
    let resp = agent
        .get(url)
        .set("User-Agent", "tinyasr-voice/0.1")
        .call()
        .map_err(|e| e.to_string())?;

    let total_bytes = resp
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok());

    let mut reader = resp.into_reader();
    let mut out = File::create(dest).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut downloaded: u64 = 0;
    let mut last_report: u64 = 0;

    on_progress(DownloadProgress {
        file_id: spec.id.to_string(),
        label: spec.label.to_string(),
        file_index,
        total_files,
        downloaded_bytes: 0,
        total_bytes,
        stage: "downloading".to_string(),
    });

    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        downloaded += n as u64;
        if downloaded - last_report >= 256 * 1024 {
            last_report = downloaded;
            on_progress(DownloadProgress {
                file_id: spec.id.to_string(),
                label: spec.label.to_string(),
                file_index,
                total_files,
                downloaded_bytes: downloaded,
                total_bytes,
                stage: "downloading".to_string(),
            });
        }
    }
    out.flush().map_err(|e| e.to_string())?;

    on_progress(DownloadProgress {
        file_id: spec.id.to_string(),
        label: spec.label.to_string(),
        file_index,
        total_files,
        downloaded_bytes: downloaded,
        total_bytes,
        stage: "downloading".to_string(),
    });

    if downloaded < 10_000 {
        return Err(format!("downloaded file too small ({downloaded} bytes)"));
    }
    Ok(())
}

fn decompress_gzip(src: &Path, dst: &Path) -> Result<(), String> {
    let f = File::open(src).map_err(|e| e.to_string())?;
    let mut decoder = GzDecoder::new(BufReader::new(f));
    let mut out = File::create(dst).map_err(|e| e.to_string())?;
    std::io::copy(&mut decoder, &mut out).map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())?;
    Ok(())
}
