use crate::engine::resample_linear;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use tinyasr::SAMPLE_RATE;

#[derive(Debug, Clone, serde::Serialize)]
pub struct AudioDeviceInfo {
    pub name: String,
    pub is_default: bool,
}

pub struct AudioCapture {
    stream: Stream,
}

impl AudioCapture {
    pub fn list_input_devices() -> Vec<AudioDeviceInfo> {
        let host = cpal::default_host();
        let default_name = host.default_input_device().and_then(|d| d.name().ok());
        let Ok(devices) = host.input_devices() else {
            return Vec::new();
        };
        devices
            .filter_map(|d| {
                let name = d.name().ok()?;
                let is_default = default_name.as_deref() == Some(name.as_str());
                Some(AudioDeviceInfo { name, is_default })
            })
            .collect()
    }

    pub fn start(
        preferred_device: Option<&str>,
        audio_tx: Sender<Vec<f32>>,
        rms_out: Arc<Mutex<f32>>,
    ) -> Result<Self, String> {
        let host = cpal::default_host();
        let device = if let Some(name) = preferred_device.filter(|n| !n.trim().is_empty()) {
            host.input_devices()
                .ok()
                .and_then(|mut it| it.find(|d| d.name().ok().as_deref() == Some(name)))
                .or_else(|| host.default_input_device())
        } else {
            host.default_input_device()
        }
        .ok_or_else(|| "No microphone / input audio device found".to_string())?;

        let supported = device
            .default_input_config()
            .map_err(|e| format!("Failed to read input device config: {e}"))?;

        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let src_rate = config.sample_rate.0;
        let channels = config.channels.max(1) as usize;

        let err_fn = |err| eprintln!("Audio stream error: {err}");

        let stream = match sample_format {
            SampleFormat::F32 => {
                let tx = audio_tx;
                let rms = rms_out;
                device.build_input_stream(
                    &config,
                    move |data: &[f32], _| push_interleaved(data, channels, src_rate, &tx, &rms),
                    err_fn,
                    None,
                )
            }
            SampleFormat::I16 => {
                let tx = audio_tx;
                let rms = rms_out;
                device.build_input_stream(
                    &config,
                    move |data: &[i16], _| {
                        let floats: Vec<f32> = data.iter().map(|&s| s as f32 / i16::MAX as f32).collect();
                        push_interleaved(&floats, channels, src_rate, &tx, &rms);
                    },
                    err_fn,
                    None,
                )
            }
            SampleFormat::U16 => {
                let tx = audio_tx;
                let rms = rms_out;
                device.build_input_stream(
                    &config,
                    move |data: &[u16], _| {
                        let floats: Vec<f32> = data
                            .iter()
                            .map(|&s| (s as f32 - 32768.0) / 32768.0)
                            .collect();
                        push_interleaved(&floats, channels, src_rate, &tx, &rms);
                    },
                    err_fn,
                    None,
                )
            }
            other => return Err(format!("Unsupported microphone sample format: {other:?}")),
        }
        .map_err(|e| format!("Failed to open microphone stream: {e}"))?;

        stream
            .play()
            .map_err(|e| format!("Failed to start microphone capture: {e}"))?;

        Ok(Self { stream })
    }

    pub fn stop(self) {
        let _ = self.stream.pause();
        drop(self.stream);
    }
}

fn push_interleaved(
    data: &[f32],
    channels: usize,
    src_rate: u32,
    tx: &Sender<Vec<f32>>,
    rms_out: &Arc<Mutex<f32>>,
) {
    if data.is_empty() {
        return;
    }
    let mut mono = Vec::with_capacity(data.len() / channels + 1);
    let mut sq_sum = 0.0f32;
    for frame in data.chunks(channels) {
        let v: f32 = frame.iter().copied().sum::<f32>() / frame.len() as f32;
        sq_sum += v * v;
        mono.push(v);
    }
    let rms = (sq_sum / mono.len().max(1) as f32).sqrt().clamp(0.0, 1.0);
    if let Ok(mut g) = rms_out.lock() {
        *g = *g * 0.45 + rms * 0.55;
    }
    let out = if src_rate == SAMPLE_RATE {
        mono
    } else {
        resample_linear(&mono, src_rate, SAMPLE_RATE)
    };
    let _ = tx.send(out);
}
