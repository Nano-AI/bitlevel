//! Plays the Doom machine's Speaker through the default audio output. The runner feeds
//! [`SoundEvent`]s into a [`Mixer`]; the audio callback mixes its voices in real time.

use bitlevel_sim::{SOUND_CHANNELS, SoundEvent};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use std::sync::{Arc, Mutex};

/// Headroom so eight loud voices together don't clip.
const MASTER: f32 = 0.35;

struct Voice {
    samples: Arc<[u8]>,
    /// Position in source samples, and source samples per output frame.
    pos: f32,
    step: f32,
    left: f32,
    right: f32,
}

/// Up to [`SOUND_CHANNELS`] voices of 8-bit unsigned samples, mixed to stereo f32.
pub struct Mixer {
    voices: [Option<Voice>; SOUND_CHANNELS],
    out_rate: f32,
}

fn volume(v: u8) -> f32 {
    v as f32 / 255.0 * MASTER
}

impl Mixer {
    pub fn new(out_rate: f32) -> Self {
        Self { voices: Default::default(), out_rate }
    }

    pub fn apply(&mut self, e: SoundEvent) {
        match e {
            SoundEvent::Start { channel, samples, rate, vol_l, vol_r } => {
                if let Some(v) = self.voices.get_mut(channel) {
                    *v = (rate > 0 && !samples.is_empty()).then(|| Voice {
                        samples,
                        pos: 0.0,
                        step: rate as f32 / self.out_rate,
                        left: volume(vol_l),
                        right: volume(vol_r),
                    });
                }
            }
            SoundEvent::Volume { channel, vol_l, vol_r } => {
                if let Some(Some(v)) = self.voices.get_mut(channel) {
                    (v.left, v.right) = (volume(vol_l), volume(vol_r));
                }
            }
            SoundEvent::Stop { channel } => {
                if let Some(v) = self.voices.get_mut(channel) {
                    *v = None;
                }
            }
        }
    }

    pub fn silence(&mut self) {
        self.voices = Default::default();
    }

    /// Mix one stereo frame (linear interpolation between source samples).
    fn next_frame(&mut self) -> (f32, f32) {
        let (mut l, mut r) = (0.0, 0.0);
        for slot in &mut self.voices {
            let Some(v) = slot else { continue };
            let i = v.pos as usize;
            let Some(&a) = v.samples.get(i) else {
                *slot = None;
                continue;
            };
            let b = v.samples.get(i + 1).copied().unwrap_or(a);
            let t = v.pos - i as f32;
            let s = ((a as f32 + (b as f32 - a as f32) * t) - 128.0) / 128.0;
            l += s * v.left;
            r += s * v.right;
            v.pos += v.step;
        }
        (l.clamp(-1.0, 1.0), r.clamp(-1.0, 1.0))
    }

    /// Fill an interleaved buffer of `channels` per frame (mono gets the average).
    pub fn fill<T: Sample + FromSample<f32>>(&mut self, out: &mut [T], channels: usize) {
        for frame in out.chunks_mut(channels.max(1)) {
            let (l, r) = self.next_frame();
            match frame {
                [m] => *m = T::from_sample((l + r) * 0.5),
                [a, b, rest @ ..] => {
                    *a = T::from_sample(l);
                    *b = T::from_sample(r);
                    rest.fill(T::from_sample(0.0));
                }
                [] => {}
            }
        }
    }
}

/// The audio device, opened on the first sound (so a silent run never touches audio).
#[derive(Default)]
pub struct SoundOut {
    mixer: Option<Arc<Mutex<Mixer>>>,
    _stream: Option<cpal::Stream>,
    unavailable: bool,
}

impl SoundOut {
    pub fn play(&mut self, events: Vec<SoundEvent>) {
        if events.is_empty() || (self.mixer.is_none() && !self.open()) {
            return;
        }
        if let Some(m) = &self.mixer
            && let Ok(mut m) = m.lock()
        {
            for e in events {
                m.apply(e);
            }
        }
    }

    pub fn silence(&mut self) {
        if let Some(m) = &self.mixer
            && let Ok(mut m) = m.lock()
        {
            m.silence();
        }
    }

    /// `false` (and never retried) when there is no usable output device. Tests stay silent.
    fn open(&mut self) -> bool {
        if self.unavailable || cfg!(test) {
            return false;
        }
        let opened = (|| {
            let device = cpal::default_host().default_output_device()?;
            let supported = device.default_output_config().ok()?;
            let format = supported.sample_format();
            let config: cpal::StreamConfig = supported.into();
            let mixer = Arc::new(Mutex::new(Mixer::new(config.sample_rate as f32)));
            let stream = match format {
                SampleFormat::F32 => build::<f32>(&device, config, mixer.clone()),
                SampleFormat::I16 => build::<i16>(&device, config, mixer.clone()),
                SampleFormat::I32 => build::<i32>(&device, config, mixer.clone()),
                _ => None,
            }?;
            stream.play().ok()?;
            Some((mixer, stream))
        })();
        match opened {
            Some((mixer, stream)) => {
                self.mixer = Some(mixer);
                self._stream = Some(stream);
                true
            }
            None => {
                self.unavailable = true;
                false
            }
        }
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mixer: Arc<Mutex<Mixer>>,
) -> Option<cpal::Stream> {
    let channels = config.channels as usize;
    device
        .build_output_stream(
            config,
            // ponytail: a short Mutex hold per buffer; a lock-free ring if it ever glitches.
            move |out: &mut [T], _: &cpal::OutputCallbackInfo| match mixer.lock() {
                Ok(mut m) => m.fill(out, channels),
                Err(_) => out.fill(T::from_sample(0.0)),
            },
            |e| eprintln!("audio output error: {e}"),
            None,
        )
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixer_plays_a_sample_once_at_its_rate_and_pans() {
        // Source at half the output rate: each sample spans two output frames.
        let mut m = Mixer::new(2000.0);
        m.apply(SoundEvent::Start {
            channel: 0,
            samples: Arc::from(&[255u8, 255][..]),
            rate: 1000,
            vol_l: 255,
            vol_r: 0,
        });
        let mut out = [0.0f32; 12];
        m.fill(&mut out, 2);
        let full = 127.0 / 128.0 * MASTER;
        assert!((out[0] - full).abs() < 1e-5 && out[1] == 0.0, "left only: {out:?}");
        assert!((out[6] - full).abs() < 1e-5, "4th frame still playing: {out:?}");
        assert_eq!(&out[8..], &[0.0; 4], "then the voice ends");

        m.apply(SoundEvent::Start {
            channel: 1,
            samples: Arc::from(&[0u8; 8][..]),
            rate: 2000,
            vol_l: 255,
            vol_r: 255,
        });
        m.apply(SoundEvent::Stop { channel: 1 });
        let mut out = [1.0f32; 4];
        m.fill(&mut out, 2);
        assert_eq!(out, [0.0; 4], "stopped voices are silent");
    }
}
