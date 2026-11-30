---
name: audio-rig
description: Hear audio on this machine without touching its real devices. Loads a virtual microphone, a virtual speaker and a probe into PipeWire, optionally feeds the speaker back into the microphone late and quieter, synthesizes speech, records both sides on one clock and transcribes them, with beet_av's rig test measuring and asserting on what was heard. Use to prove anything in beet_av or a spoken thread by ear, ie a loopback, a call, echo cancellation.
---

# The audio rig

An agent on this machine can hear. The rig gives it a virtual microphone and a virtual speaker in PipeWire: it speaks into a call or a pipeline with synthesized speech, records what comes back, transcribes it and measures it. The devices live in `rig.sh` beside this file; the measuring is `beet_av`'s rig test.

## Rules

This is the operator's working machine.

- The rig never changes the session's default sink or source. `up` checks they are unchanged after loading, and `down` warns if they changed while it was up.
- Every device is the rig's own and named explicitly: nothing plays on the operator's speakers and nothing opens their microphone or camera (the Logitech BRIO, `/dev/video0`). Code under test is pointed at the rig's devices by name, never at `default`.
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

## Procedure

A claim heard on the rig is a test, so it holds the next time too. `crates/beet_av/tests/rig.rs` is the reference, run by `just test-av-rig` and ignored by default:

1. `Rig::up` runs `rig.sh down` then `rig.sh up [--feedback ..]`, and its drop runs `down`, pass or fail.
2. The code under test opens the rig's devices by name through `beet_av` and plays into the microphone itself (`AudioOutput::open("beet-rig-mic")`), so nothing but the devices comes from the shell. `Rig::say` synthesizes speech with `rig.sh say` and reads the wav back.
3. `Probe::during` records `beet-rig-probe`, the microphone on the left and the speaker on the right, while the scenario runs.
4. It asserts on what was heard through `signal_ext`: frequency and level over the `active` region, delay by `onset` for a tone and by `correlate` for speech, and for speech the speaker side's transcript (`Rig::transcribe`, `rig.sh transcribe`).
5. Each scenario logs its numbers and keeps both sides as wavs, transcripts beside them, under `.agents/tmp/rig/`; quote them in the report.

A later phase hearing something new adds a scenario there. For a look by hand, `rig.sh with -- <script>` runs anything against the devices, `record` and `split` capture the probe, and `play` feeds the microphone.

## Reading the numbers

- A tone's correlation repeats every period, so its delay is the onset's. Speech correlates at one lag only, so its delay is the correlation's; its onset moves with the gain control.
- The delay's sign follows the probe's channels: positive when the speaker follows the microphone. A feedback check, which plays on the speaker and hears it on the microphone, reads negative.
- Noise suppression treats a steady tone as noise and fades it within a second or two, so a tone goes through with noise suppression and gain control off (`EchoConfig::ECHO_ONLY`, the loopback's `process:false`). Speech goes through with them on, and the gain control brings it near full scale.
- A dropout of a few milliseconds reads as a tone a hertz or more low over two seconds, so a tone's frequency is held to half a hertz.
- A transcript matching what was said, word for word, is the test that speech came back as itself.
