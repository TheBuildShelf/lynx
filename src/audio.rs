//! Audio capture + mixing. Up to three WASAPI sources (system loopback, one app's audio,
//! microphone) are mixed into one constant-rate 48 kHz stereo f32 stream and piped to ffmpeg.

use std::process::ChildStdin;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(Clone)]
pub struct AudioSpec {
    pub system: bool,
    pub app_pid: Option<u32>, // capture only this process (and children) instead of all system audio
    pub mic: bool,
    pub gain_system: f32,
    pub gain_mic: f32,
}

impl AudioSpec {
    pub fn any(&self) -> bool { self.system || self.app_pid.is_some() || self.mic }
}

pub const RATE: u32 = 48_000;
pub const CH: u16 = 2;

#[cfg(windows)]
mod imp {
    use super::*;
    use std::collections::VecDeque;
    use std::io::Write;
    use std::sync::atomic::Ordering;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use wasapi::{initialize_mta, AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

    type Q = Arc<Mutex<VecDeque<f32>>>;

    #[derive(Clone, Copy)]
    enum Kind { System, App(u32), Mic }

    fn capture(kind: Kind, q: Q, stop: Arc<AtomicBool>) -> Result<(), Box<dyn std::error::Error>> {
        initialize_mta().ok()?;
        let fmt = WaveFormat::new(32, 32, SampleType::Float, RATE as usize, CH as usize, None);
        let (mut client, buf_hns) = match kind {
            Kind::App(pid) => (AudioClient::new_application_loopback_client(pid, true)?, 0),
            Kind::System => {
                let dev = DeviceEnumerator::new()?.get_default_device(Direction::Render)?;
                let c = dev.get_iaudioclient()?;
                let (_, min) = c.get_device_period()?;
                (c, min)
            }
            Kind::Mic => {
                let dev = DeviceEnumerator::new()?.get_default_device(Direction::Capture)?;
                let c = dev.get_iaudioclient()?;
                let (_, min) = c.get_device_period()?;
                (c, min)
            }
        };
        let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: buf_hns };
        client.initialize_client(&fmt, Direction::Capture, mode, None)?;
        let ev = client.set_get_eventhandle()?;
        let cap = client.get_audiocaptureclient()?;
        let mut raw: VecDeque<u8> = VecDeque::new();
        client.start_stream()?;
        while !stop.load(Ordering::SeqCst) {
            let n = cap.get_next_packet_size()?.unwrap_or(0);
            if n > 0 {
                cap.read_from_device_to_deque(&mut raw)?;
                let mut q = q.lock().unwrap();
                while raw.len() >= 4 {
                    let b = [raw.pop_front().unwrap(), raw.pop_front().unwrap(), raw.pop_front().unwrap(), raw.pop_front().unwrap()];
                    q.push_back(f32::from_le_bytes(b));
                }
                while q.len() > RATE as usize * CH as usize { q.pop_front(); } // keep <= 1 s
            }
            // loopback delivers no events during silence: a timeout is normal
            let _ = ev.wait_for_event(100);
        }
        let _ = client.stop_stream();
        Ok(())
    }

    pub fn spawn(spec: AudioSpec, mut stdin: ChildStdin, stop: Arc<AtomicBool>) {
        let mut sources: Vec<(Q, f32)> = vec![];
        let mut add = |kind: Kind, gain: f32| {
            let q: Q = Arc::new(Mutex::new(VecDeque::new()));
            sources.push((q.clone(), gain));
            let st = stop.clone();
            std::thread::spawn(move || { if let Err(e) = capture(kind, q, st) { eprintln!("audio source failed: {e}"); } });
        };
        if let Some(pid) = spec.app_pid { add(Kind::App(pid), spec.gain_system); }
        else if spec.system { add(Kind::System, spec.gain_system); }
        if spec.mic { add(Kind::Mic, spec.gain_mic); }

        std::thread::spawn(move || {
            let t0 = Instant::now();
            let mut written: u64 = 0; // frames
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
                let expected = (t0.elapsed().as_secs_f64() * RATE as f64) as u64;
                if expected < written + 480 { continue; }
                let frames = (expected - written) as usize;
                let mut out = vec![0f32; frames * CH as usize];
                for (q, gain) in &sources {
                    let mut q = q.lock().unwrap();
                    for s in out.iter_mut() {
                        match q.pop_front() { Some(v) => *s += v * gain, None => break }
                    }
                }
                let mut bytes = Vec::with_capacity(out.len() * 4);
                for s in out { bytes.extend_from_slice(&s.clamp(-1.0, 1.0).to_le_bytes()); }
                if stdin.write_all(&bytes).is_err() { break; }
                written += frames as u64;
            }
        });
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn spawn(_spec: AudioSpec, _stdin: ChildStdin, _stop: Arc<AtomicBool>) {}
}

pub use imp::spawn;
