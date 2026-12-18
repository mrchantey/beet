---
name: audio-rig
description: Hear and see on this machine without touching its real devices. Loads a virtual microphone, a virtual speaker, a probe and optionally a virtual camera, feeds the speaker back into the microphone late and quieter if asked, synthesizes speech, records both sides on one clock and transcribes them, with the rig tests measuring and asserting on what was heard and seen. Use to prove anything in beet_av, speech, perceive-act or a spoken thread by ear or by eye, ie a loopback, a call, echo cancellation, a camera's still.
---

# The audio rig

An agent on this machine can hear and see. The rig gives it a virtual microphone and a virtual speaker in PipeWire, and a virtual camera in V4L2: it speaks into a call or a pipeline with synthesized speech, records what comes back, transcribes it and measures it, and shows a camera a known picture. The devices live in `rig.sh` beside this file; the measuring is the rig tests, on `beet_av`'s `AudioRig` and `Probe` (its `rig` feature).

## Rules

This is the operator's working machine.

- The rig never changes the session's default sink or source. `up` checks they are unchanged after loading, and `down` warns if they changed while it was up.
- Every device is the rig's own and named explicitly: nothing plays on the operator's speakers and nothing opens their microphone or camera (the Logitech BRIO, `/dev/video0` to `/dev/video3`). Code under test is pointed at the rig's devices by name, never at `default`.
- A browser's speech is pointed at the rig by environment: `PULSE_SINK=beet-rig-speaker` for what it plays and `PULSE_SOURCE=beet-rig-mic.monitor` for what its speech recognition records, since Chrome's recognition records the system's default source, never the fake device a test's `getUserMedia` answers. Its synthesis goes through the rig's own speech-dispatcher (`--speech`). Only ever set them inside `rig.sh with`, since a name that does not exist falls back to the operator's own device.
- A stream on a rig device falls back to the operator's when the device goes, so nothing may outlive `down`: the rig's own players and recorders are pinned (`node.dont-fallback`, they error instead), and `down` stops every player and recorder aimed at a rig device and the rig's speech-dispatcher before it removes the devices. Code under test names a rig device for every stream it opens, its fallbacks included, ie perceive-act's agent speaks before its head binds, so the rig's copy of it names the rig's speaker. Never `pkill -f` a pattern from a command line that itself holds the pattern: it kills its own shell.
- A new scenario is watched once for leaks: snapshot `pw-link -l -I` while it runs and through `down`, and confirm nothing links into an `alsa_output` port.
- The rig removes everything it loaded when it exits, pass or fail: always run work inside `rig.sh with -- ...`, whose trap runs `down`. After a crash, `rig.sh down` alone removes any module whose arguments name `beet-rig`.
- Synthesize with `rig.sh say` (espeak-ng) or Kokoro's server directly, never the operator's `tts`, which ducks every other stream on the machine.
- Transcribe with `rig.sh transcribe`, which passes `--keep-gpu` so the operator's dictation and speech daemons keep running.

## The devices

| name | what it is |
| --- | --- |
| `beet-rig-mic` | the virtual microphone: a mono null sink. `rig.sh play` plays into it, and code opens it as an input, which captures what plays to it |
| `beet-rig-speaker` | the virtual speaker: a mono null sink code plays to |
| `beet-rig-probe` | a stereo null sink fed the microphone on the left and the speaker on the right, so one recording holds both sides on one clock |

The microphone is a sink rather than an `Audio/Source/Virtual` node because cpal's PipeWire host lists no virtual sources; it opens a sink as an input by capturing its monitor. `beet_av` names devices by PipeWire node name, so `AudioInput::open("beet-rig-mic")` and `AudioOutput::open("beet-rig-speaker")` reach them.

With `--feedback DELAY_S GAIN` a `pw-loopback` plays the speaker into the microphone `DELAY_S` seconds late at a linear `GAIN`, as an open speaker in a room would be heard. PipeWire's own graph adds about 10 ms to the delay. Never run feedback under a loopback that plays the microphone on the speaker: the two make a howl.

## The camera

With `--camera` the rig adds `beet-rig-camera`, a v4l2loopback device of its own, through the module's control device, and ffmpeg shows it `rig.sh pattern`, one still frame of ffmpeg's `testsrc` at 640x480, so a test compares what a camera saw against the picture it was shown. `down` kills the producer and deletes the device. `beet_av` opens it by its card label, `VideoInput::open("beet-rig-camera")`.

The module loads at boot with no devices and its control device open to the seat's user, so the rig adds and removes its camera with no root. On the operator's machines that setup, with speech-dispatcher and everything `beet_av` needs to build, is `just install-av-dev` in `~/me/arch-config` (its script's header says what and why); elsewhere it is `v4l2loopback-dkms`, `v4l2loopback-utils`, the running kernel's headers, a `modules-load.d` entry, `options v4l2loopback devices=0`, and the udev rule `KERNEL=="v4l2loopback", TAG+="uaccess"`.

## Speech

With `--speech` the rig runs a speech-dispatcher of its own on a private socket, espeak-ng alone, speaking through PipeWire on `beet-rig-speaker` (`PIPEWIRE_NODE`), and `with` points clients at it by `SPEECHD_ADDRESS`. Chromium on Linux speaks through speech-dispatcher, so this is how a browser's synthesis is heard. The stock config is never used: it loads a `dummy` module that plays its message through `aplay`, which no sink setting reaches, and its pulse output (0.12.1) now and then never reports a message's end, which Chrome waits on.

## Procedure

A claim heard on the rig is a test, so it holds the next time too. Each is ignored by default:

| suite | recipe | what it proves |
| --- | --- | --- |
| `crates/beet_av/tests/rig.rs` | `just test-av-rig` | the loopback, the feedback, the native camera's still of the virtual camera |
| `crates/beet-cli/tests/rig.rs` | `just test-cli-rig` | Kokoro's speech on the speaker, OpenAI's recognition of the microphone (a small paid call), perceive-act v1 speaking and taking stills, run as the real `beet` binary |
| `crates/beet-cli/tests/vector_rig.rs` | `just test-vector-rig` | a timeline's sound played live through `beet_vector`'s live mixer, at its pitches, lengths and fades with no dropout, and lines Kokoro speaks apart, derived as clips and cues and played as one passage, by their transcript, kept for an ear to judge |
| `crates/beet-cli/tests/voice_rig.rs` | `just test-voice-rig` | spoken threads against the live OpenAI Realtime API (small paid calls), in this process on the rig's devices: a turn based question answered, speech over the reply silencing it in a semi duplex thread and a full duplex call, the last two again with `--feedback`, and a cut with nobody speaking; its recordings, reports and timings in `.agents/tmp/rig/voice/` |
| `beet_av`'s `web_speech` browser tests | `just test-av-speech-browser` | the browser's recognition of the microphone and its synthesis on the speaker, in headless Chromium |

1. `AudioRig::up` runs `rig.sh down` then `rig.sh up [--feedback ..] [--camera]`, and its drop runs `down`, pass or fail.
2. The code under test opens the rig's devices by name through `beet_av` and plays into the microphone itself (`AudioOutput::open(AudioRig::MIC)`), so nothing but the devices comes from the shell. `AudioRig::say` synthesizes speech with `rig.sh say` and reads the wav back.
3. `Probe::during` records `beet-rig-probe`, the microphone on the left and the speaker on the right, while the scenario runs.
4. It asserts on what was heard through `signal_ext`: frequency and level over the `active` region, delay by `onset` for a tone and by `correlate` for speech, and for speech the speaker side's transcript (`AudioRig::transcribe`, `rig.sh transcribe`); on what was seen, cell by cell against `AudioRig::pattern`.
5. Each scenario logs its numbers and keeps what it heard and saw, wavs, stills and transcripts, under `.agents/tmp/rig/`; quote them in the report.

A later phase hearing something new adds a scenario to the suite closest to it. For a look by hand, `rig.sh with -- <script>` runs anything against the devices, `record` and `split` capture the probe, and `play` feeds the microphone.

## Reading the numbers

- A tone's correlation repeats every period, so its delay is the onset's. Speech correlates at one lag only, so its delay is the correlation's; its onset moves with the gain control.
- The delay's sign follows the probe's channels: positive when the speaker follows the microphone. A feedback check, which plays on the speaker and hears it on the microphone, reads negative.
- Noise suppression treats a steady tone as noise and fades it within a second or two, so a tone goes through with noise suppression and gain control off (`EchoConfig::ECHO_ONLY`, the loopback's `process:false`). Speech goes through with them on, and the gain control brings it near full scale.
- A dropout of a few milliseconds reads as a tone a hertz or more low over two seconds, so a tone's frequency is held to half a hertz.
- A camera's still goes through two jpeg encodes and the device's yuyv, so each cell of an 8 by 6 grid is held to 24 of 255 per channel.
- A transcript matching what was said, word for word, is the test that speech came back as itself.
