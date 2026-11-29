# beet_av

Audio and video devices as a target agnostic seam, and the processing that sits between a device and a wire: echo cancellation, resampling and codecs.

## What it holds

- **The device seam.** Code that wants a microphone asks for an `AudioInput` by device name and never names a backend. `AudioInput` and `AudioOutput` are handles over a stream of frames, each frame plain PCM carrying its rate and channels, so a test builds one over a scripted stream with no backend installed at all. The seam is shaped so a camera could follow it: nothing in it is audio only where video would need otherwise.
- **The processing.** Resampling to and from 48 kHz (`resample`), echo cancellation, noise suppression and gain control against the audio that actually played (`echo`), and 20 ms Opus frames (`opus`).
- **No device by default.** A runtime with no device declared has none, and nothing opens a microphone on its own.

## What it never holds

No network and no model provider. A peer, its tracks and data channels are `beet_net`'s, behind its `webrtc` feature, and a provider's session over the two is `beet_thread`'s `realtime` module. Keeping devices, processing and codec apart from any transport is what lets a later speech to text or text to speech path reuse this crate whole.

## Backends

A backend is installed as the http transport is (`crates/beet_net/src/client/send.rs`): one `AvBackend`, the one its features select, else the one an adapter crate installed at startup, a second install refused.

| feature | backend | targets |
| --- | --- | --- |
| `cpal` | cpal, each callback only copying into a preallocated `crossbeam-queue` ring | native |
| `media_devices` | the browser's media devices, answering PCM frames and its native track for a browser peer | wasm |
| none | the backend an adapter crate installed, ie an esp I2S microphone | any |

Nothing in this crate names a downstream backend, and with no backend feature the seam and its frame types still build. The installed backend is a process global, as the http client is; tests are unaffected since a scripted handle needs no backend, and a test installing one runs in its own process.

## Building

With no features this crate needs only rust. Each feature adds its own requirements:

| feature | requires |
| --- | --- |
| `cpal` | on Linux, the ALSA headers (`alsa-lib` on Arch, `libasound2-dev` on Debian) and `pkg-config` |
| `opus` | CMake and a C compiler, since `opus` builds libopus from source and links it statically |
| `resample`, `echo` | nothing, both are pure rust |
| `media_devices` | a browser, and a secure origin for the microphone |

On a PipeWire desktop cpal's ALSA host reaches PipeWire through its ALSA layer, so a device is listed by its ALSA name.
