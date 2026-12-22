//! One cpal input stream shared by N listeners. First subscribe opens; last unsubscribe closes.

use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use thiserror::Error;

pub type AudioCallback = Arc<dyn Fn(&[f32]) + Send + Sync>;

#[derive(Debug, Error)]
pub enum HubError {
    #[error("no audio input device available")]
    NoDevice,
    #[error("audio device '{0}' not found")]
    DeviceNotFound(String),
    #[error("cpal error: {0}")]
    Cpal(String),
}

#[derive(Default)]
struct ListenerState {
    listeners: Vec<(u64, AudioCallback)>,
    next_id: u64,
}

struct HubInner {
    listeners: Arc<Mutex<ListenerState>>,
    stream: Option<Stream>,
    sample_rate: u32,
    device_name: Option<String>,
}

#[derive(Clone)]
pub struct MicCaptureHub {
    inner: Arc<Mutex<HubInner>>,
}

impl Default for MicCaptureHub {
    fn default() -> Self {
        Self::new()
    }
}

impl MicCaptureHub {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(HubInner {
                listeners: Arc::new(Mutex::new(ListenerState {
                    listeners: Vec::new(),
                    next_id: 1,
                })),
                stream: None,
                sample_rate: 16_000,
                device_name: None,
            })),
        }
    }

    pub fn is_running(&self) -> bool {
        self.inner.lock().unwrap().stream.is_some()
    }

    pub fn listener_count(&self) -> usize {
        self.inner
            .lock()
            .unwrap()
            .listeners
            .lock()
            .unwrap()
            .listeners
            .len()
    }

    pub fn subscribe(
        &self,
        callback: AudioCallback,
        sample_rate: u32,
        _channels: u16,
        device_name: Option<&str>,
    ) -> Result<u64, HubError> {
        let mut inner = self.inner.lock().unwrap();
        let id = {
            let mut state = inner.listeners.lock().unwrap();
            let id = state.next_id;
            state.next_id += 1;
            state.listeners.push((id, callback));
            id
        };
        if inner.stream.is_none() {
            inner.sample_rate = sample_rate;
            inner.device_name = normalize_device(device_name);
            let stream = open_stream(
                sample_rate,
                inner.device_name.clone(),
                dispatch_callback(inner.listeners.clone()),
            )?;
            stream.play().map_err(|e| HubError::Cpal(e.to_string()))?;
            inner.stream = Some(stream);
        }
        Ok(id)
    }

    pub fn unsubscribe(&self, id: u64) {
        let mut inner = self.inner.lock().unwrap();
        let empty = {
            let mut state = inner.listeners.lock().unwrap();
            state.listeners.retain(|(lid, _)| *lid != id);
            state.listeners.is_empty()
        };
        if empty {
            inner.stream = None;
        }
    }

    pub fn set_device(&self, device_name: Option<&str>) -> Result<(), HubError> {
        let wanted = normalize_device(device_name);
        let (sample_rate, running, listeners) = {
            let inner = self.inner.lock().unwrap();
            if inner.device_name == wanted {
                return Ok(());
            }
            (
                inner.sample_rate,
                inner.stream.is_some(),
                inner.listeners.clone(),
            )
        };
        {
            let mut inner = self.inner.lock().unwrap();
            inner.device_name = wanted.clone();
            inner.stream = None;
        }
        if !running {
            return Ok(());
        }
        let stream = open_stream(sample_rate, wanted, dispatch_callback(listeners))?;
        stream.play().map_err(|e| HubError::Cpal(e.to_string()))?;
        self.inner.lock().unwrap().stream = Some(stream);
        Ok(())
    }
}

fn dispatch_callback(listeners: Arc<Mutex<ListenerState>>) -> Arc<dyn Fn(&[f32]) + Send + Sync> {
    Arc::new(move |data: &[f32]| {
        let callbacks = {
            let state = listeners.lock().unwrap();
            state
                .listeners
                .iter()
                .map(|(_, cb)| cb.clone())
                .collect::<Vec<_>>()
        };
        for cb in callbacks {
            cb(data);
        }
    })
}

fn normalize_device(device_name: Option<&str>) -> Option<String> {
    match device_name {
        None | Some("") | Some("Default") => None,
        Some(name) => Some(name.to_string()),
    }
}

pub fn list_input_devices() -> Vec<String> {
    let host = cpal::default_host();
    let mut labels = vec!["Default".to_string()];
    if let Ok(devices) = host.input_devices() {
        for (idx, device) in devices.enumerate() {
            if let Ok(name) = device.name() {
                labels.push(format!("{idx}: {name}"));
            }
        }
    }
    labels
}

fn find_device(device_name: Option<&str>) -> Result<cpal::Device, HubError> {
    let host = cpal::default_host();
    match device_name {
        None | Some("Default") | Some("") => host.default_input_device().ok_or(HubError::NoDevice),
        Some(name) => {
            let devices = host
                .input_devices()
                .map_err(|e| HubError::Cpal(e.to_string()))?;
            for device in devices {
                if device.name().ok().as_deref() == Some(name) {
                    return Ok(device);
                }
            }
            Err(HubError::DeviceNotFound(name.to_string()))
        }
    }
}

fn open_stream(
    sample_rate: u32,
    device_name: Option<String>,
    callback: Arc<dyn Fn(&[f32]) + Send + Sync>,
) -> Result<Stream, HubError> {
    let device = find_device(device_name.as_deref())?;
    let mut supported = device
        .supported_input_configs()
        .map_err(|e| HubError::Cpal(e.to_string()))?;
    let config = supported
        .find(|c| {
            c.channels() >= 1
                && c.min_sample_rate().0 <= sample_rate
                && c.max_sample_rate().0 >= sample_rate
        })
        .map(|c| c.with_sample_rate(cpal::SampleRate(sample_rate)))
        .or_else(|| device.default_input_config().ok())
        .ok_or_else(|| HubError::Cpal("no supported input config".to_string()))?;

    let stream_config: StreamConfig = config.clone().into();
    let in_channels = stream_config.channels as usize;

    match config.sample_format() {
        SampleFormat::F32 => build_converted_stream(&device, &stream_config, in_channels, callback, |s: f32| s),
        SampleFormat::I16 => build_converted_stream(&device, &stream_config, in_channels, callback, |s: i16| {
            s as f32 / 32768.0
        }),
        SampleFormat::U8 => build_converted_stream(&device, &stream_config, in_channels, callback, |s: u8| {
            (s as f32 - 128.0) / 128.0
        }),
        SampleFormat::I32 => build_converted_stream(&device, &stream_config, in_channels, callback, |s: i32| {
            s as f32 / 2147483648.0
        }),
        other => Err(HubError::Cpal(format!(
            "unsupported sample format {other:?}"
        ))),
    }
}

fn build_converted_stream<T, F>(
    device: &cpal::Device,
    stream_config: &StreamConfig,
    in_channels: usize,
    callback: Arc<dyn Fn(&[f32]) + Send + Sync>,
    convert: F,
) -> Result<Stream, HubError>
where
    T: cpal::SizedSample,
    F: Fn(T) -> f32 + Send + 'static,
{
    device
        .build_input_stream(
            stream_config,
            move |data: &[T], _| {
                let converted: Vec<f32> = data.iter().copied().map(&convert).collect();
                let mono = downmix_f32(&converted, in_channels);
                callback(&mono);
            },
            |err| eprintln!("mic stream error: {err}"),
            None,
        )
        .map_err(|e| HubError::Cpal(e.to_string()))
}

fn downmix_f32(data: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return data.to_vec();
    }
    data.chunks(channels)
        .map(|frame| frame.iter().copied().sum::<f32>() / channels as f32)
        .collect()
}
