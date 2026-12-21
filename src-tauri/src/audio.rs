//! Microphone capture. The stream lives on its own thread because it is not Send.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;

pub const RATE: u32 = 16_000;
const MAX_SECONDS: usize = 90;

type Session = (mpsc::Sender<()>, JoinHandle<Vec<f32>>);

#[derive(Default)]
pub struct Recorder {
    session: Mutex<Option<Session>>,
    /// Loudness of the most recent audio, 0 to 1, stored as f32 bits.
    level: Arc<AtomicU32>,
    active: Arc<AtomicBool>,
    /// Set to drop all but the last moment of what has been recorded, without
    /// closing the microphone. Used while waiting through long silences.
    forget: Arc<AtomicBool>,
    /// What has been recorded so far, at the microphone's own rate, so it can
    /// be read while the recording goes on.
    live: Arc<Mutex<Vec<f32>>>,
    rate: Arc<AtomicU32>,
}

/// Names of the microphones on this computer.
pub fn devices() -> Vec<String> {
    cpal::default_host()
        .input_devices()
        .map(|list| list.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

impl Recorder {
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    /// Throws away the silence recorded so far. The microphone stays open, so
    /// nothing said next is cut off.
    pub fn forget(&self) {
        self.forget.store(true, Ordering::Relaxed);
    }

    /// A copy of the recording so far, mono at 16 kHz, without stopping it.
    pub fn snapshot(&self) -> Vec<f32> {
        let copy = self.live.lock().unwrap().clone();
        crate::trace(format_args!("snapshot: {} raw samples at {} Hz", copy.len(), self.rate.load(Ordering::Relaxed)));
        resample(&copy, self.rate.load(Ordering::Relaxed), RATE)
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    /// Starts recording from the named microphone, or the default one when the name is empty.
    pub fn start(&self, device: &str) -> Result<(), String> {
        let mut slot = self.session.lock().unwrap();
        if slot.is_some() {
            return Err("Already listening.".into());
        }
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let (device, level, forget) = (device.to_string(), self.level.clone(), self.forget.clone());
        forget.store(false, Ordering::Relaxed);
        self.live.lock().unwrap().clear();
        let (live, rate) = (self.live.clone(), self.rate.clone());
        let handle = std::thread::spawn(move || record(&device, level, forget, live, rate, stop_rx, ready_tx));
        match ready_rx.recv() {
            Ok(Ok(())) => {
                self.active.store(true, Ordering::Relaxed);
                *slot = Some((stop_tx, handle));
                Ok(())
            }
            Ok(Err(e)) => Err(e),
            Err(_) => Err("The microphone could not be started.".into()),
        }
    }

    /// Stops and returns mono samples at 16 kHz.
    pub fn stop(&self) -> Result<Vec<f32>, String> {
        let (stop_tx, handle) = self.session.lock().unwrap().take().ok_or("Not listening.")?;
        self.active.store(false, Ordering::Relaxed);
        self.level.store(0f32.to_bits(), Ordering::Relaxed);
        let _ = stop_tx.send(());
        handle.join().map_err(|_| "The recording thread failed.".to_string())
    }
}

fn record(wanted: &str, level: Arc<AtomicU32>, forget: Arc<AtomicBool>, buf: Arc<Mutex<Vec<f32>>>, live_rate: Arc<AtomicU32>, stop: mpsc::Receiver<()>, ready: mpsc::Sender<Result<(), String>>) -> Vec<f32> {
    let fail = |msg: String| {
        let _ = ready.send(Err(msg));
        Vec::new()
    };
    let host = cpal::default_host();
    // A microphone that was unplugged since it was chosen falls back to the default.
    let chosen = if wanted.is_empty() {
        None
    } else {
        host.input_devices().ok().and_then(|mut list| list.find(|d| d.name().map(|n| n == wanted).unwrap_or(false)))
    };
    let Some(device) = chosen.or_else(|| host.default_input_device()) else {
        return fail("No microphone found.".into());
    };
    let config = match device.default_input_config() {
        Ok(c) => c,
        Err(e) => return fail(format!("Microphone error: {e}")),
    };
    let channels = config.channels() as usize;
    let rate = config.sample_rate().0;
    live_rate.store(rate, Ordering::Relaxed);
    let cap = rate as usize * MAX_SECONDS;
    let on_error = |e| eprintln!("microphone stream error: {e}");

    // Mixes interleaved frames down to mono.
    fn push<T: Copy>(buf: &Mutex<Vec<f32>>, level: &AtomicU32, forget: &AtomicBool, data: &[T], channels: usize, cap: usize, conv: impl Fn(T) -> f32) {
        let mut b = buf.lock().unwrap();
        if forget.swap(false, Ordering::Relaxed) {
            // Keep the last second and a half: the start of a word may already be in it.
            let keep = cap / MAX_SECONDS * 3 / 2;
            let drop = b.len().saturating_sub(keep);
            b.drain(..drop);
        }
        if b.len() >= cap {
            return;
        }
        let mut peak = 0f32;
        for frame in data.chunks(channels.max(1)) {
            let sample = frame.iter().map(|s| conv(*s)).sum::<f32>() / frame.len() as f32;
            peak = peak.max(sample.abs());
            b.push(sample);
        }
        level.store(peak.min(1.0).to_bits(), Ordering::Relaxed);
    }

    let stream_config: cpal::StreamConfig = config.clone().into();
    let b = buf.clone();
    let (l1, l2, l3) = (level.clone(), level.clone(), level);
    let (f1, f2, f3) = (forget.clone(), forget.clone(), forget);
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(&stream_config, move |d: &[f32], _: &_| push(&b, &l1, &f1, d, channels, cap, |s| s), on_error, None),
        cpal::SampleFormat::I16 => device.build_input_stream(&stream_config, move |d: &[i16], _: &_| push(&b, &l2, &f2, d, channels, cap, |s| s as f32 / 32768.0), on_error, None),
        cpal::SampleFormat::U16 => device.build_input_stream(&stream_config, move |d: &[u16], _: &_| push(&b, &l3, &f3, d, channels, cap, |s| (s as f32 - 32768.0) / 32768.0), on_error, None),
        other => return fail(format!("Unsupported microphone format: {other:?}")),
    };
    let stream = match stream {
        Ok(s) => s,
        Err(e) => return fail(format!("Microphone error: {e}. Check the Microphone permission.")),
    };
    if let Err(e) = stream.play() {
        return fail(format!("Microphone error: {e}"));
    }
    let _ = ready.send(Ok(()));
    let _ = stop.recv();
    drop(stream);
    let samples = std::mem::take(&mut *buf.lock().unwrap());
    resample(&samples, rate, RATE)
}

/// Linear resampling; plenty for speech recognition.
pub fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let len = (input.len() as f64 / ratio) as usize;
    (0..len)
        .map(|i| {
            let pos = i as f64 * ratio;
            let i0 = pos as usize;
            let i1 = (i0 + 1).min(input.len() - 1);
            let t = (pos - i0 as f64) as f32;
            input[i0] * (1.0 - t) + input[i1] * t
        })
        .collect()
}

/// 16-bit mono WAV, for transcription APIs.
pub fn wav(samples: &[f32]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resample_halves() {
        let out = resample(&[0.0, 1.0, 0.0, 1.0, 0.0, 1.0], 32_000, 16_000);
        assert_eq!(out.len(), 3);
    }

    #[test]
    fn wav_header() {
        let w = wav(&[0.0; 100]);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(w.len(), 44 + 200);
    }
}
