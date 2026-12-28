//! What the computer plays and what the microphone hears, together in one track.

use super::Shared;
use super::time::SECOND;
use std::collections::VecDeque;
use std::io::Write;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;
use velora_core::log;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::core::Result;

pub const RATE: u32 = 48_000;
/// Samples are written this late, so that those that were heard have arrived.
const LATE: i64 = SECOND / 7;

fn samples(time: i64) -> i64 {
    time * RATE as i64 / SECOND
}

/// The sound that is still to be written, from a known moment on.
#[derive(Default)]
struct Track {
    /// How much is already gone.
    written: i64,
    ahead: VecDeque<[f32; 2]>,
}

impl Track {
    /// Adds some sound to what there is from a sample on. What is already gone is lost.
    fn mix(&mut self, at: i64, sound: &[[f32; 2]]) {
        let late = (self.written - at).clamp(0, sound.len() as i64) as usize;
        let from = (at + late as i64 - self.written).max(0) as usize;
        let sound = &sound[late..];
        if self.ahead.len() < from + sound.len() {
            self.ahead.resize(from + sound.len(), [0.0; 2]);
        }
        for (there, new) in self.ahead.range_mut(from..from + sound.len()).zip(sound) {
            there[0] += new[0];
            there[1] += new[1];
        }
    }

    /// Everything until a sample, with silence where nothing was heard.
    fn take(&mut self, until: i64) -> Vec<u8> {
        let count = (until - self.written).max(0) as usize;
        self.written += count as i64;
        let mut out = Vec::with_capacity(count * 8);
        for _ in 0..count {
            let pair = self.ahead.pop_front().unwrap_or_default();
            pair.iter().for_each(|v| out.extend(v.clamp(-1.0, 1.0).to_le_bytes()));
        }
        out
    }
}

/// Where the next piece of a source goes: right after the last one, unless there was a gap. Its dates tremble a
/// little, and following them would be heard.
fn place(next: Option<i64>, dated: i64) -> i64 {
    match next {
        Some(next) if (next - dated).abs() < RATE as i64 / 40 => next,
        _ => dated,
    }
}

struct Source {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    next: Option<i64>,
}

impl Source {
    fn open(flow: EDataFlow) -> Result<Self> {
        unsafe {
            let system: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = system.GetDefaultAudioEndpoint(flow, if flow == eRender { eConsole } else { eCommunications })?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = WAVEFORMATEX {
                wFormatTag: 3, // Numbers with decimals.
                nChannels: 2,
                nSamplesPerSec: RATE,
                nAvgBytesPerSec: RATE * 8,
                nBlockAlign: 8,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            if flow == eRender {
                flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
            }
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, SECOND / 2, 0, &format, None)?;
            let capture = client.GetService()?;
            client.Start()?;
            Ok(Self { client, capture, next: None })
        }
    }

    /// Hands over what was heard since the last time, with its date.
    fn hear(&mut self, mut take: impl FnMut(i64, &[[f32; 2]], &mut Option<i64>)) -> Result<()> {
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut count, mut flags, mut date) = (std::ptr::null_mut(), 0, 0, 0);
                self.capture.GetBuffer(&mut data, &mut count, &mut flags, None, Some(&mut date))?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                if !silent && !data.is_null() {
                    take(date as i64, std::slice::from_raw_parts(data as *const [f32; 2], count as usize), &mut self.next);
                }
                self.capture.ReleaseBuffer(count)?;
            }
        }
        Ok(())
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

/// Writes the sound of the recording until it ends. `pipe` opens once somebody reads from it.
pub fn run(shared: &Shared, pipe: impl FnOnce() -> std::io::Result<std::fs::File>) {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut pipe = match pipe() {
        Ok(pipe) => pipe,
        Err(e) => return log!("sound: {e}"),
    };
    let mut track = Track::default();
    let mut sources: [Option<Source>; 2] = [None, None];
    // One that does not open is tried again from time to time, in case it is plugged in.
    let mut again = [0u32; 2];
    loop {
        std::thread::sleep(Duration::from_millis(12));
        let end = shared.end.get().copied();
        for (i, (flow, wanted)) in [(eRender, &shared.sound), (eCapture, &shared.microphone)].into_iter().enumerate() {
            if !wanted.load(Relaxed) {
                sources[i] = None;
                again[i] = 0;
                continue;
            }
            if sources[i].is_none() {
                if again[i] > 0 {
                    again[i] -= 1;
                    continue;
                }
                sources[i] = Source::open(flow).inspect_err(|e| log!("sound {i}: {e}")).ok();
                again[i] = 160;
            }
            let paused = shared.paused.load(Relaxed);
            let Some(source) = &mut sources[i] else { continue };
            let heard = source.hear(|date, sound, next| {
                let Some(time) = shared.time.at(date).filter(|_| !paused) else {
                    *next = None;
                    return;
                };
                let at = place(*next, samples(time));
                track.mix(at, sound);
                *next = Some(at + sound.len() as i64);
            });
            if let Err(e) = heard {
                // It was unplugged, or another one was chosen.
                log!("sound {i}: {e}");
                sources[i] = None;
                again[i] = 40;
            }
        }
        let until = match end {
            Some(end) => samples(end),
            None => samples((shared.time.recorded() - LATE).max(0)),
        };
        if let Err(e) = pipe.write_all(&track.take(until)) {
            if end.is_none() {
                shared.fail(format!("sound: {e}"));
            }
            return;
        }
        if end.is_some() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(bytes: &[u8]) -> Vec<f32> {
        bytes.as_chunks::<8>().0.iter().map(|b| f32::from_le_bytes(b[..4].try_into().unwrap())).collect()
    }

    #[test]
    fn both_sources_are_added_where_they_were_heard() {
        let mut t = Track::default();
        t.mix(2, &[[0.5, 0.5]; 2]);
        t.mix(3, &[[0.25, 0.25]; 3]);
        assert_eq!(heard(&t.take(5)), [0.0, 0.0, 0.5, 0.75, 0.25]);
        // Late: only what still has a place.
        t.mix(4, &[[0.1, 0.1], [0.2, 0.2]]);
        assert_eq!(heard(&t.take(8)), [0.45, 0.0, 0.0]);
        // Too loud together.
        t.mix(8, &[[0.8, 0.8]]);
        t.mix(8, &[[0.8, 0.8]]);
        assert_eq!(heard(&t.take(9)), [1.0]);
        assert!(t.take(9).is_empty() && t.take(3).is_empty());
    }

    #[test]
    fn small_differences_in_the_dates_are_not_followed() {
        assert_eq!(place(None, 700), 700);
        assert_eq!(place(Some(1000), 1100), 1000);
        assert_eq!(place(Some(1000), 90_000), 90_000);
    }
}
