+++
title = "beet_av"

[RouteMeta]
visibility = "unlisted"
+++

# beet_av

`beet_av` is audio and video devices as a seam any target can sit behind, and the processing between a device and a wire. Code that wants a microphone asks for an `AudioInput` by device name and never names a backend: the same code reads a laptop's microphone through PipeWire, a browser tab's through its media devices, or a board's I2S microphone through a backend its adapter crate installed.

An `AudioInput` is a stream of plain PCM frames, each carrying its rate and channels, and an `AudioOutput` takes frames and keeps what actually played as the echo reference. A test builds either over a script with no backend at all.

```rust,ignore
use beet_av::prelude::*;

let input = AudioInput::open("beet-rig-mic").await?;
let output = AudioOutput::open("beet-rig-speaker").await?;
// microphone to speaker through everything voice goes through but a network
Loopback::new(input, output, EchoConfig::default())?
  .run(Duration::from_secs(5))
  .await?;
```

A camera is a `VideoInput` opened the same way, and since its consumer usually wants one picture rather than every frame, it answers a jpeg still on demand:

```rust,ignore
let mut camera = VideoInput::open("default").await?;
let photo = camera.still(StillOptions::default().with_max_edge(1024)).await?;
```

Speech is a device too, to a caller: a `SpeechSynth` speaks a line and a `SpeechRecognizer` transcribes one, each over whichever provider a scene declares above whoever speaks or listens, a scripted mock in a test, the browser's own speech in a tab, or a model provider's audio api through [beet_thread](/docs/crates/beet_thread). Not every provider can do everything, so each says what it supports and refuses the rest.

Moving between providers is a word in the document, and nothing that speaks changes:

```html
<!-- Kokoro on this machine, no key -->
<ModelSpeechSynth provider="Kokoro"/>
<!-- hosted, its key the `OPENROUTER_API_KEY` record -->
<ModelSpeechSynth provider="OpenRouter"/>
```

Between a device and a wire sit the stages a spoken conversation needs, each behind its feature: resampling to 48 kHz, echo cancellation with noise suppression and gain control, 20 ms Opus packets, and a playout that puts packets back in order, conceals a lost one and drops everything queued at once when the person speaks over it. A `VoiceThread` runs both halves on a thread of their own, packets in and out, which is how a spoken conversation reaches a native microphone and speaker. Nothing here reaches a network: a peer and its tracks are [beet_net](/docs/crates/beet_net)'s, and a provider's conversation over the two is [beet_thread](/docs/crates/beet_thread)'s.
