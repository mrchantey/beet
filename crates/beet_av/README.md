# beet_av

Target-agnostic audio devices and the processing between a device and a transport, including echo cancellation, resampling, and codecs.

## What it holds

- **The device seam.** Code that wants a microphone asks for an `AudioInput` by device name and never names a backend. `AudioInput` is a stream of `AudioFrame`, plain interleaved PCM carrying its `AudioFormat`, its rate and channels, and the instant it was captured. `AudioOutput` queues frames for play, keeps what actually played as the echo reference, and drops everything queued at once on `clear`. `AvBackend` lists a backend's devices and opens them by name, `DeviceInfo::DEFAULT` naming each kind's default.
- **The rings.** A device callback copies into or out of a `CaptureRing` or `PlaybackRing`, fixed slots preallocated when the ring is made, so the callback never allocates, locks or logs. Every backend uses them, a downstream one included.
- **Scripted devices.** `AudioInput::scripted` and `AudioOutput::scripted` answer a handle and its test side, per instance and needing no backend: the test pushes what the microphone captures and renders what the speaker plays, as a device callback would.
- **The processing.** `Resampler` streams mono audio between rates (`resample`). `EchoCanceller` runs echo cancellation, noise suppression and gain control against the audio that actually played (`echo`). `OpusEncoder` and `OpusDecoder` carry voice in 20 ms packets (`opus`). From them, `CaptureWorker` turns a microphone into packets, encoded silence while muted, and `Playout` plays received packets, back in order by a `ReorderBuffer`, a lost one concealed, dropping what is queued at once on `silence` and answering how much of the response was heard. `Loopback` joins the two with no network between.
- **Measurement.** `signal_ext` makes tones and noise and reads back their frequency, level and correlation, so a test or a rig can tell audio came back as itself.
- **No device by default.** A runtime with no device declared has none, and nothing opens a microphone on its own.

## What it never holds

No network and no model provider. A peer, its tracks and data channels are `beet_net`'s, behind its `webrtc` feature, and a provider's session over the two is `beet_thread`'s `realtime` module. Keeping devices, processing and codec apart from any transport is what lets a later speech to text or text to speech path reuse this crate whole.

## Backends

A backend is installed as the http transport is (`crates/beet_net/src/client/send.rs`): the one this build's features select, else the one an adapter crate installed at startup with `AvBackend::install`, a second install refused.

| feature | backend | targets |
| --- | --- | --- |
| `cpal` | `CpalBackend`: PipeWire on Linux, falling back to ALSA where no PipeWire daemon runs, CoreAudio, WASAPI | native |
| `media_devices` | `MediaDevicesBackend`: the browser's media devices, answering PCM frames and, for a browser peer, the microphone's own track (`AudioInput::media_stream`) | wasm |
| none | the backend an adapter crate installed, ie an esp I2S microphone | any |

Nothing in this crate names a downstream backend, and with no backend feature the seam and its frame types still build, `no_std` included. The installed backend is a process global, as the http client is; tests are unaffected since a scripted handle needs no backend, and a test installing one runs in its own process. As with the http transport, a feature's backend wins over an installed one, so a build that enables `cpal` anywhere in its dependency graph opens devices through cpal.

On Linux cpal reaches PipeWire natively, so a device is named by its PipeWire node name, ie a virtual sink loaded under its own name; a sink opened as an input captures what plays to it. The browser's speaker plays only on the default device, and the browser cancels its own echo, so it keeps no rendered reference.

## Building

With no features this crate needs only rust. Each feature adds its own requirements:

| feature | requires |
| --- | --- |
| `cpal` | on Linux, the PipeWire and ALSA headers (`pipewire` and `alsa-lib` on Arch, `libpipewire-0.3-dev` and `libasound2-dev` on Debian), `pkg-config` and libclang |
| `opus` | CMake and a C compiler, since `opus` builds libopus from source and links it statically; native only |
| `resample`, `echo` | nothing, both are pure rust |
| `media_devices` | a browser, a secure origin for the microphone, and a person's gesture before an audio context runs |

The capture and playout stages need `resample`, `echo` and `opus` together, so they are native only.
