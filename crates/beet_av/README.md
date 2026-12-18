# beet_av

Target-agnostic audio devices and the processing between a device and a transport, including echo cancellation, resampling, and codecs.

## What it holds

- **The device seam.** Code that wants a microphone asks for an `AudioInput` by device name and never names a backend. `AudioInput` is a stream of `AudioFrame`, plain interleaved PCM carrying its `AudioFormat`, its rate and channels, and the instant it was captured. `AudioOutput` queues frames for play, keeps what actually played as the echo reference, and drops everything queued at once on `clear`. `AvBackend` lists a backend's devices and opens them by name, `DeviceInfo::DEFAULT` naming each kind's default.
- **Cameras.** A `VideoInput` is a camera by name, a stream of `VideoFrame`, each its width, height and `PixelFormat` (`Rgb8`, `Rgba8`, or an encoded `Jpeg`) and the instant it was captured. Since a camera's consumer often wants one picture rather than every frame, it answers the newest frame on demand (`latest`) and a **still**, a jpeg of it (`still`, bounded by `StillOptions`): a camera already encoding jpeg answers its own, a browser encodes through its canvas, anything else is encoded by the `jpeg` feature. `VideoInput::hold` keeps a camera open on a local task as a `HeldCamera`, a `Send` component any entity can hold and ask for stills. `VideoInput::scripted` plays given frames in turn, a still being a jpeg frame (`VideoFrame::from_jpeg`).
- **Speakers held by a scene.** `<Speaker device="beet-rig-speaker"/>` opens an output by name as the document builds and holds it on a local task as a `HeldSpeaker`, a `Send` component any entity can play frames on or clear, as a `HeldCamera` holds a camera, which is where `beet_vector`'s live mixer plays a timeline's sound.
- **Speech.** Text to speech through a **synthesizer** (`SpeechSynth`) and speech to text through a **recognizer** (`SpeechRecognizer`), each a handle over the provider a scene declares above whoever speaks or listens, found by ancestry (`SpeechQuery`), as a blob store is. A synthesizer answers a **clip** (`AudioClip`: PCM with its rate and channels, or an encoded file whose media type says what it is) for a line (`synthesize`), or speaks a line through an `AudioOutput` or on a speaker of its own (`speak`), by default the clip resampled to the device's format and played. A recognizer answers a **transcript** (`Transcript`, the text of one utterance) for a clip (`transcribe`), or listens to an `AudioInput` or a microphone of its own (`listen`), each utterance's **deltas** (`TranscriptEvent::Delta`, the utterance so far, each replacing the last) landing before its transcript. A declared synthesizer lands its `SpeechVoice` beside it, the provider and voice it speaks in as text, so a file derived from its speech names the voice in its provenance. Not every provider can do everything: each declares what it supports (`SpeechCapability`), as a table store declares its capabilities, and a call it cannot answer is refused naming the provider and what it lacks, never emulated.
- **The rings** (`ring`, on by default). A device callback copies into or out of a `CaptureRing` or `PlaybackRing`, fixed slots preallocated when the ring is made, so the callback never allocates, locks or logs; `RingSource` and `RingSink` are the handles over them, for any backend, a downstream one included.
- **Scripted devices** (`ring`). `AudioInput::scripted` and `AudioOutput::scripted` answer a handle and its test side, per instance and needing no backend: the test pushes what the microphone captures and renders what the speaker plays, as a device callback would.
- **Speech providers.** `MockSpeechSynth` answers a tone clip a tenth of a second a word and records each line, and `MockSpeechRecognizer` answers scripted transcripts and records each clip, per instance. The browser's own Web Speech is `WebSpeechSynth` and `WebSpeechRecognizer` (`media_devices`): its synthesizer speaks on the browser's speaker and answers no clip, its recognizer hears the browser's microphone and takes no frames, and a host with no recognition, ie Firefox, refuses the declaration naming itself.
- **The processing.** `Resampler` streams mono audio between rates (`resample`). `EchoCanceller` runs echo cancellation, noise suppression and gain control against the audio that actually played (`echo`). `OpusEncoder` and `OpusDecoder` carry voice in 20 ms packets (`opus`). From them, `CaptureWorker` turns a microphone into packets, encoded silence while muted, a mute or an unmute cutting off by when audio was captured rather than when it is processed, so what was captured before an unmute and is still queued is never sent, and `Playout` plays received packets, back in order by a `ReorderBuffer`, a lost one concealed, holding a little whenever the speaker runs dry so its first callback is never short, dropping what is queued at once on `silence` and answering how much of the response was heard. `Loopback` joins the two with no network between, and `VoiceThread` joins them across a transport: a microphone and a speaker serviced on a thread of their own, since devices are never `Send`, each packet the microphone completes handed to its sender and each one received played, a silence dropping what is queued and whatever arrives until the next response begins. Echo cancellation notices a microphone that hears no echo at all, ie a headset, and suppresses nothing (AEC3's HMM transparent mode), so a person's first words over the speaker are never swallowed.
- **Actions and declarations.** `AvPlugin` registers the speech providers this build has, and with `action` and the native pipeline `AudioLoopback`, which drives a `Loopback` from a document, both devices named.
- **The rig** (`rig`). `AudioRig` and `Probe`, the audio rig's devices loaded around a test and what they heard, for any crate's rig test in this workspace (`.agents/skills/audio-rig`).
- **Measurement.** `signal_ext` makes tones and noise, shapes a tone's `envelope` so it starts and stops without a click, and reads back their frequency, level, correlation and where a sound is (`active_range`), so a test or a rig can tell audio came back as itself.
- **No device by default.** A runtime with no device declared has none, and nothing opens a microphone on its own.

## What it never holds

No network and no model provider. A peer, its tracks and data channels are `beet_net`'s, behind its `webrtc` feature, and a provider's session over the two is `beet_thread`'s `realtime` module. A speech provider that reaches a network implements the speech seam downstream, ie `beet_thread`'s `OpenAiSpeechSynth` and `OpenAiSpeechRecognizer` over OpenAI's audio api and any server speaking it, a local Kokoro among them; the browser's speech is the browser's, as its devices are. Keeping devices, processing and codec apart from any transport is what lets the realtime and the speech paths share this crate whole.

## Backends

A backend is held as the http transport is, in a `BackendSlot`: the one an adapter crate installed at startup with `AvBackend::install` wins whatever features are enabled, and where none is installed the first open installs the one this build's features select (`AvBackend::try_install_default`), erroring if there is none. Installing after that first open is refused.

| feature | backend | targets |
| --- | --- | --- |
| `cpal` | `NativeBackend`'s microphones and speakers: PipeWire on Linux, falling back to ALSA where no PipeWire daemon runs, CoreAudio, WASAPI | native |
| `camera` | `NativeBackend`'s cameras, through nokhwa: V4L2 on Linux, AVFoundation on macOS, Media Foundation on Windows | native |
| `media_devices` | `MediaDevicesBackend`: the browser's media devices, answering PCM frames and, for a browser peer, the microphone's own track (`AudioInput::media_stream`), and cameras, a page's preview taking their stream (`VideoInput::media_stream`) | wasm |
| none | the backend an adapter crate installed, ie an esp I2S microphone | any |

Nothing in this crate names a downstream backend, and with no feature at all the seam's types still build, `no_std` included, needing only `beet_core`. The installed backend is a process global, as the http client is; tests are unaffected since a scripted handle needs no backend, and a test installing one runs in its own process.

`NativeBackend` answers each kind of device its features enable and refuses the rest naming the feature, so a build with `camera` alone opens cameras and no microphone. On Linux cpal reaches PipeWire natively, so a device is named by its PipeWire node name, ie a virtual sink loaded under its own name; a sink opened as an input captures what plays to it. A native camera is named by its index or what a person calls it, ie a v4l2loopback device's card label; several nodes of one webcam share its name, and the first that captures is opened. It is opened at the largest format within 1080p at 15 frames a second or faster, jpeg preferred, and captured on a thread of its own. The browser's speaker plays only on the default device, and the browser cancels its own echo, so it keeps no rendered reference. A browser camera plays into a video element of its own and is read through an offscreen canvas.

## Building

With no features this crate needs only rust. Each feature adds its own requirements:

| feature | requires |
| --- | --- |
| `cpal` | on Linux, the PipeWire and ALSA headers (`pipewire` and `alsa-lib` on Arch, `libpipewire-0.3-dev` and `libasound2-dev` on Debian), `pkg-config` and libclang |
| `opus` | CMake and a C compiler, since `opus` builds libopus from source and links it statically; native only |
| `camera` | nothing past rust on Linux, since nokhwa's V4L2 bindings are pure rust and its mjpeg decoder, which builds mozjpeg's C, is left off; the platform's own frameworks on macOS and Windows |
| `ring`, `resample`, `echo`, `jpeg`, `action` | nothing, all are pure rust |
| `rig` | what `cpal` and `camera` need, and this workspace's audio rig: PipeWire, `ffmpeg`, `espeak-ng`, and for its camera `v4l2loopback` loaded with its control device writable (`.agents/skills/audio-rig`) |
| `media_devices` | a browser, a secure origin for the microphone and camera, and a person's gesture before an audio context runs |

The capture and playout stages need `resample`, `echo` and `opus` together, so they are native only.
