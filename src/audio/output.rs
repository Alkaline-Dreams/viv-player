//! The way out to the speakers.

use anyhow::Result;
use rodio::{
    cpal::{
        self,
        traits::{DeviceTrait, HostTrait},
    },
    mixer::Mixer,
};

#[cfg(target_os = "android")]
pub use android::Output;
#[cfg(not(target_os = "android"))]
pub use desktop::Output;

fn device_called(name: &str) -> Option<cpal::Device> {
    let mut devices = cpal::default_host().output_devices().ok()?;
    devices.find(|dev| dev.description().is_ok_and(|desc| desc.name() == name))
}

#[cfg(not(target_os = "android"))]
mod desktop {
    use anyhow::Context as _;
    use rodio::{DeviceSinkBuilder, MixerDeviceSink};

    use super::{Mixer, Result, device_called};

    pub struct Output(MixerDeviceSink);

    impl Output {
        pub fn open(device_name: Option<&str>) -> Result<Self> {
            let wanted = device_name.and_then(device_called).and_then(|dev| {
                DeviceSinkBuilder::from_device(dev)
                    .and_then(|b| b.open_sink_or_fallback())
                    .ok()
            });
            let mut sink = match wanted {
                Some(sink) => sink,
                None => DeviceSinkBuilder::open_default_sink()
                    .context("could not open audio output device")?,
            };
            sink.log_on_drop(false);
            Ok(Self(sink))
        }

        pub fn mixer(&self) -> &Mixer {
            self.0.mixer()
        }

        pub fn wake(&self) {}

        /// Do something that waits for the output to take more sound.
        pub fn answer<T>(&self, ask: impl FnOnce() -> T) -> T {
            ask()
        }

        pub fn tend(&self, _quiet: bool) {}
    }
}

/// A phone can't sleep while anything is sent to the speakers, even silence, so
/// this stops when nothing plays. It also starts over when Android closes it,
/// which happens when headphones come or go.
#[cfg(target_os = "android")]
mod android {
    use std::{
        cell::{Cell, RefCell},
        num::NonZero,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
            mpsc::{self, RecvTimeoutError},
        },
        thread,
        time::{Duration, Instant},
    };

    use anyhow::Context as _;
    use rodio::{
        cpal::{BufferSize, ErrorKind, Stream, StreamConfig, traits::StreamTrait},
        mixer::{MixerSource, mixer},
    };

    use super::{DeviceTrait, HostTrait, Mixer, Result, cpal, device_called};

    /// How long nothing has to play first. Longer than any sound effect.
    const PATIENCE: Duration = Duration::from_secs(5);
    /// How long to wait after a failure to open it.
    const RETRY: Duration = Duration::from_secs(1);
    /// A running output takes more sound at least this often.
    const ANSWER: Duration = Duration::from_millis(250);

    pub struct Output {
        device_name: Option<String>,
        config: StreamConfig,
        mixer: Mixer,
        /// What the mixer makes. Outlives the stream that plays it.
        sound: Arc<Mutex<MixerSource>>,
        stream: RefCell<Option<Stream>>,
        /// Android has closed the stream.
        closed: Arc<AtomicBool>,
        resting: Cell<bool>,
        quiet_since: Cell<Option<Instant>>,
        failed: Cell<Option<Instant>>,
    }

    impl Output {
        pub fn open(device_name: Option<&str>) -> Result<Self> {
            const FAILED: &str = "could not open audio output device";
            let mut config = device(device_name)
                .context(FAILED)?
                .default_output_config()
                .context(FAILED)?
                .config();
            // About 50 ms.
            config.buffer_size = BufferSize::Fixed(2048);
            let channels = NonZero::new(config.channels).context(FAILED)?;
            let rate = NonZero::new(config.sample_rate).context(FAILED)?;
            let (mixer, sound) = mixer(channels, rate);
            let output = Self {
                device_name: device_name.map(str::to_owned),
                config,
                mixer,
                sound: Arc::new(Mutex::new(sound)),
                stream: RefCell::new(None),
                closed: Arc::default(),
                resting: Cell::new(false),
                quiet_since: Cell::new(None),
                failed: Cell::new(None),
            };
            output.start().context(FAILED)?;
            Ok(output)
        }

        pub fn mixer(&self) -> &Mixer {
            &self.mixer
        }

        /// Something is about to play.
        pub fn wake(&self) {
            self.quiet_since.set(None);
            if self.closed.load(Ordering::Relaxed) || self.stream.borrow().is_none() {
                self.start_over();
            } else if self.resting.get() {
                let stream = self.stream.borrow();
                let started = stream.as_ref().is_some_and(|s| s.play().is_ok());
                drop(stream);
                if started {
                    self.resting.set(false);
                } else {
                    self.start_over();
                }
            }
        }

        /// Do something that waits for the output to take more sound, like
        /// seeking. While the output rests or is gone it never would, so then
        /// the sound is taken here and thrown away.
        pub fn answer<T>(&self, ask: impl FnOnce() -> T) -> T {
            let running = self.stream.borrow().is_some()
                && !self.resting.get()
                && !self.closed.load(Ordering::Relaxed);
            let mut patience = if running { ANSWER } else { Duration::ZERO };
            let (done, asking) = mpsc::channel::<()>();
            let sound = &self.sound;
            thread::scope(|scope| {
                scope.spawn(move || {
                    while asking.recv_timeout(patience) == Err(RecvTimeoutError::Timeout) {
                        if let Ok(mut sound) = sound.lock() {
                            sound.by_ref().take(1024).for_each(drop);
                        }
                        patience = Duration::from_millis(1);
                    }
                });
                let answer = ask();
                drop(done);
                answer
            })
        }

        /// Call this often. `quiet` is whether nothing plays.
        pub fn tend(&self, quiet: bool) {
            if !quiet {
                let working = !self.closed.load(Ordering::Relaxed) && !self.resting.get();
                if !working || self.stream.borrow().is_none() {
                    self.wake();
                }
                self.quiet_since.set(None);
                return;
            }
            let since = self.quiet_since.get().unwrap_or_else(Instant::now);
            self.quiet_since.set(Some(since));
            if !self.resting.get() && since.elapsed() >= PATIENCE {
                if let Some(stream) = &*self.stream.borrow() {
                    // Fails if it's closed, and then it's quiet too.
                    stream.pause().ok();
                }
                self.resting.set(true);
            }
        }

        fn start_over(&self) {
            if self.failed.get().is_some_and(|at| at.elapsed() < RETRY) {
                return;
            }
            let result = self.start();
            if let Err(err) = &result {
                log::warn!("Couldn't open the audio output again: {err:#}");
            }
            self.failed.set(result.is_err().then(Instant::now));
        }

        fn start(&self) -> Result<()> {
            // The old one has to let go of the sound first.
            self.stream.take();
            self.closed.store(false, Ordering::Relaxed);
            let (sound, closed) = (self.sound.clone(), self.closed.clone());
            let stream = device(self.device_name.as_deref())
                .context("there's no output device")?
                .build_output_stream::<f32, _, _>(
                    self.config,
                    move |data, _| {
                        let mut sound = sound.try_lock().ok();
                        for sample in data {
                            *sample = sound.as_mut().and_then(|s| s.next()).unwrap_or(0.);
                        }
                    },
                    move |err| {
                        // Being late with some sound is no reason to start over.
                        if err.kind() != ErrorKind::Xrun {
                            log::info!("The audio output stopped: {err}");
                            closed.store(true, Ordering::Relaxed);
                        }
                    },
                    None,
                )?;
            stream.play()?;
            self.stream.replace(Some(stream));
            self.resting.set(false);
            Ok(())
        }
    }

    /// The device called `name`, or the default one if it's `None` or not there.
    fn device(name: Option<&str>) -> Option<cpal::Device> {
        name.and_then(device_called)
            .or_else(|| cpal::default_host().default_output_device())
    }
}
