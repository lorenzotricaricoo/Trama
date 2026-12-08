//! Transcription tests that need no model: the pipeline, the timeline and the job, with a
//! fake detector and a fake recognizer. Tests with the real model are in
//! `transcription_model.rs` (ignored by default).
//!
//! The fake audio is made of tones: the fake detector hears any tone as speech, and the
//! fake recognizer "reads" each tone as a word chosen by its pitch, so a test can tell
//! which audio reached the recognizer.

mod cancel;
#[path = "../common/mod.rs"]
mod common;
mod crash;
mod job;
mod pipeline;
mod real_engine;
mod timeline;
mod trashed;
mod windows_paths;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use common::events::Events;
use common::{ManualClock, library};
use trama_core::jobs::*;
use trama_core::models::{ModelSpec, transcription_model};
use trama_core::storage::*;
use trama_core::transcription::error_code;
use trama_core::transcription::*;

const RATE: usize = SAMPLE_RATE as usize;
const WINDOW: usize = 512;

/// Pitches the fake recognizer knows, and the word it reads for each.
const WORDS: &[(f32, &str)] = &[(250.0, "uno"), (500.0, "due"), (1000.0, "tre")];

fn tone(seconds: f32, hz: f32) -> Vec<f32> {
    (0..(seconds * RATE as f32) as usize)
        .map(|i| 0.3 * (2.0 * std::f32::consts::PI * hz * i as f32 / RATE as f32).sin())
        .collect()
}

fn silence(seconds: f32) -> Vec<f32> {
    vec![0.0; (seconds * RATE as f32) as usize]
}

fn concat(parts: &[Vec<f32>]) -> Vec<f32> {
    parts.concat()
}

fn rms(window: &[f32]) -> f32 {
    (window.iter().map(|s| s * s).sum::<f32>() / window.len().max(1) as f32).sqrt()
}

/// Hears any window louder than -40 dBFS as speech; closes a stretch after
/// `min_silence_s` of silence and splits it at `max_speech_s`, like Silero in sherpa-onnx.
struct FakeDetector {
    settings: VadSettings,
    position: u64,
    partial: Vec<f32>,
    open: Option<u64>,
    silent_since: Option<u64>,
    found: Vec<SpeechSpan>,
}

impl FakeDetector {
    fn new(settings: VadSettings) -> Self {
        Self {
            settings,
            position: 0,
            partial: Vec::new(),
            open: None,
            silent_since: None,
            found: Vec::new(),
        }
    }

    fn window(&mut self, speech: bool) {
        let at = self.position;
        self.position += WINDOW as u64;
        let min_silence = (self.settings.min_silence_s * RATE as f32) as u64;
        let max_speech = (self.settings.max_speech_s * RATE as f32) as u64;
        match (self.open, speech) {
            (None, true) => self.open = Some(at),
            (Some(start), true) => {
                self.silent_since = None;
                if self.position - start >= max_speech {
                    self.found.push(SpeechSpan {
                        start,
                        end: self.position,
                    });
                    self.open = Some(self.position);
                }
            }
            (Some(start), false) => {
                let since = *self.silent_since.get_or_insert(at);
                if self.position - since >= min_silence {
                    self.found.push(SpeechSpan { start, end: since });
                    self.open = None;
                    self.silent_since = None;
                }
            }
            (None, false) => {}
        }
    }
}

impl VoiceDetector for FakeDetector {
    fn accept(&mut self, samples: &[f32]) {
        self.partial.extend_from_slice(samples);
        while self.partial.len() >= WINDOW {
            let speech = rms(&self.partial[..WINDOW]) > 0.01;
            self.partial.drain(..WINDOW);
            self.window(speech);
        }
    }

    fn flush(&mut self) {
        if let Some(start) = self.open.take() {
            let end = self.silent_since.take().unwrap_or(self.position);
            self.found.push(SpeechSpan { start, end });
        }
    }

    fn pop(&mut self) -> Option<SpeechSpan> {
        (!self.found.is_empty()).then(|| self.found.remove(0))
    }

    fn in_speech(&self) -> bool {
        self.open.is_some() && self.silent_since.is_none()
    }
}

/// Reads one word per stretch of tone in what it receives, by pitch (zero crossings),
/// and counts the samples it decodes.
#[derive(Default)]
struct FakeRecognizer {
    decoded: Arc<AtomicU64>,
    windows: Vec<usize>,
}

impl SpeechRecognizer for FakeRecognizer {
    fn recognize(&mut self, samples: &[f32]) -> trama_core::transcription::Result<String> {
        self.decoded
            .fetch_add(samples.len() as u64, Ordering::SeqCst);
        self.windows.push(samples.len());
        let mut words: Vec<&str> = Vec::new();
        let mut last: Option<&str> = None;
        for block in samples.chunks(RATE / 10) {
            // Pitch from the zero crossings of the loud 10 ms pieces only, so a block
            // where a tone ends is not read as a lower one.
            let loud: Vec<&[f32]> = block
                .chunks_exact(RATE / 100)
                .filter(|piece| rms(piece) > 0.01)
                .collect();
            if loud.len() < 3 {
                last = None;
                continue;
            }
            let crossings: usize = loud
                .iter()
                .map(|piece| {
                    piece
                        .windows(2)
                        .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
                        .count()
                })
                .sum();
            let duration = (loud.len() * RATE / 100) as f32 / RATE as f32;
            let hz = crossings as f32 / 2.0 / duration;
            let word = WORDS
                .iter()
                .min_by(|a, b| (a.0 - hz).abs().total_cmp(&(b.0 - hz).abs()))
                .map(|(_, w)| *w)
                .unwrap();
            if last != Some(word) {
                words.push(word);
            }
            last = Some(word);
        }
        Ok(words.join(" "))
    }
}

/// Milliseconds rounded to tenths of a second.
fn tenths(ms: i64) -> i64 {
    (ms + 50) / 100
}

/// An engine made of the fakes.
struct FakeEngine {
    decoded: Arc<AtomicU64>,
    recognizer: FakeRecognizer,
}

impl Engine for FakeEngine {
    fn description(&self) -> String {
        "fake engine".into()
    }

    fn settings(&self) -> VadSettings {
        VadSettings::ADR_0007
    }

    fn detector(&mut self) -> trama_core::transcription::Result<Box<dyn VoiceDetector>> {
        Ok(Box::new(FakeDetector::new(VadSettings::ADR_0007)))
    }

    fn recognizer(&mut self) -> &mut dyn SpeechRecognizer {
        &mut self.recognizer
    }
}

fn fake_engine() -> FakeEngine {
    let decoded = Arc::new(AtomicU64::new(0));
    FakeEngine {
        recognizer: FakeRecognizer {
            decoded: Arc::clone(&decoded),
            windows: Vec::new(),
        },
        decoded,
    }
}

/// Writes 16 kHz samples as a 48 kHz 32-bit float WAV, like the recorder (each sample
/// repeated three times; good enough for tones).
fn write_track(path: &Path, samples: &[f32]) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 48_000,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    for &sample in samples {
        for _ in 0..3 {
            writer.write_sample(sample).unwrap();
        }
    }
    writer.finalize().unwrap();
}

// --- The job ---

/// How long to wait for an event here: this file kept its own wait, not
/// `common::events::PATIENCE` (15 s), when the event helpers were shared.
const PATIENCE: Duration = Duration::from_secs(20);

/// Loads the fake engine, or fails with a given error. Can hold every recognition until
/// a gate opens, so a test can cancel a running transcription.
#[derive(Clone, Default)]
struct FakeLoader {
    error: Option<TranscriptionError>,
    gate: Option<Arc<AtomicBool>>,
}

struct GatedEngine {
    inner: FakeEngine,
    gate: Option<Arc<AtomicBool>>,
}

impl EngineLoader for FakeLoader {
    fn load(&self) -> trama_core::transcription::Result<Box<dyn Engine>> {
        match &self.error {
            Some(err) => Err(err.clone()),
            None => Ok(Box::new(GatedEngine {
                inner: fake_engine(),
                gate: self.gate.clone(),
            })),
        }
    }
}

impl Engine for GatedEngine {
    fn description(&self) -> String {
        self.inner.description()
    }

    fn settings(&self) -> VadSettings {
        self.inner.settings()
    }

    fn detector(&mut self) -> trama_core::transcription::Result<Box<dyn VoiceDetector>> {
        self.inner.detector()
    }

    fn recognizer(&mut self) -> &mut dyn SpeechRecognizer {
        if let Some(gate) = &self.gate {
            while !gate.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        &mut self.inner.recognizer
    }
}

fn finished(event: &JobEvent) -> bool {
    !event.job.is_active() && event.progress.is_none()
}

/// A recorded meeting with both tracks, ready to transcribe.
fn recorded_meeting(library: &mut Library, language: &str) -> Id {
    let id = library
        .create_meeting(language, ManualClock::START)
        .unwrap()
        .id;
    let audio = library.root().join(Library::meeting_audio_dir(id));
    std::fs::create_dir_all(&audio).unwrap();
    write_track(
        &audio.join("me.wav"),
        &concat(&[silence(0.5), tone(1.0, 250.0), silence(4.0)]),
    );
    write_track(
        &audio.join("others.wav"),
        &concat(&[silence(2.5), tone(1.0, 500.0), silence(2.0)]),
    );
    let relative = Library::meeting_audio_dir(id);
    for role in [Role::Me, Role::Others] {
        library
            .add_track(
                id,
                &NewTrack {
                    role,
                    audio_path: relative.join(format!("{}.wav", role.as_str())),
                    timing_path: None,
                    device: None,
                },
            )
            .unwrap();
    }
    library
        .set_meeting_status(id, MeetingStatus::Processing, Some(5_500))
        .unwrap();
    id
}

fn start(loader: FakeLoader) -> (tempfile::TempDir, SharedLibrary, Runner, Events) {
    let (dir, _clock, library) = library();
    let library = Arc::new(Mutex::new(library));
    let (sink, events) = Events::sink_with(PATIENCE);
    let runner = Runner::start(
        Arc::clone(&library),
        vec![Arc::new(Transcribe::new(loader))],
        sink,
    );
    (dir, library, runner, events)
}
