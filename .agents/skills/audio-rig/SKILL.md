---
name: audio-rig
description: Hear audio on this machine without touching its real devices. Loads a virtual microphone, a virtual speaker and a probe into PipeWire, optionally feeds the speaker back into the microphone late and quieter, plays synthesized speech or tones into the microphone, records both sides on one clock, measures them and transcribes them. Use to prove anything in beet_av or a spoken thread by ear, ie a loopback, a call, echo cancellation.
---

# The audio rig

An agent on this machine can hear. The rig gives it a virtual microphone and a virtual speaker in PipeWire: it speaks into a call or a pipeline with synthesized speech, records what comes back, transcribes it and measures it. Everything lives in `rig.sh` beside this file, and its measuring tool in `measure/`.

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

1. Make what to say: `rig.sh say "a sentence" .agents/tmp/<work>/sentence.wav`, or `rig.sh tone 440 2 .agents/tmp/<work>/tone.wav`. Both are 48 kHz mono.
2. Write a small script that starts the code under test against the rig's devices, starts `rig.sh record <probe.wav> <seconds>` in the background, plays with `rig.sh play <file.wav>`, and waits for both. `RIG_MIC` and `RIG_SPEAKER` hold the device names inside `with`.
3. Run it: `rig.sh with [--feedback 0.05 0.25] -- <script>`.
4. Read it: `rig.sh measure <probe.wav>` prints each side's peak, level, frequency and onset, and the delay from microphone to speaker by onset and by correlation. `rig.sh split <probe.wav>` writes `<probe>.mic.wav` and `<probe>.speaker.wav`, and `rig.sh transcribe` writes a `.md` transcript beside each.
5. Keep the recordings, transcripts and numbers under `.agents/tmp/` and quote them in the report.

The loopback entry, a microphone played on a speaker through the whole voice pipeline, is the reference script's subject:

```sh
cargo build -p beet-cli --features av
.agents/skills/audio-rig/rig.sh with -- <script running ./target/debug/beet --entry=examples/av/loopback.bsx>
```

## Reading the numbers

- A tone's correlation repeats every period, so its delay is the onset's. Speech correlates at one lag only, so its delay is the correlation's; its onset moves with the gain control.
- The delay's sign follows the probe's channels: positive when the speaker follows the microphone. A feedback check, which plays on the speaker and hears it on the microphone, reads negative.
- Noise suppression treats a steady tone as noise and fades it within a second or two, so a tone goes through with noise suppression and gain control off (`EchoConfig::ECHO_ONLY`, the loopback's `process:false`). Speech goes through with them on, and the gain control brings it near full scale.
- A transcript matching what was said, word for word, is the test that speech came back as itself.
