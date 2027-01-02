# Perceive-act

A small floor embodied agent living a perceive-act loop: each cycle it is shown a fresh photo and answers with a single `respond-multi-modal` tool call, displaying an image on its face, saying one line in character and driving off at a chosen velocity, over and over. The loop runs until you stop it with Ctrl+C.

One model call per cycle: the `Camera` actor captures via the `take-photo` route and posts the photo straight into the thread, then the `Robot` agent (OpenAI `gpt-5.4-mini`, reasoning off, forced tool choice) answers with one `respond-multi-modal` call, which fans out to `show-image`/`speak-text`/`drive` (by default finishing the spoken line before it drives) and awaits them all, so the next photo waits for the body to stop moving. A cycle lands around 2 seconds plus speech.

## Scenes

What the robot is, and what it can display, is data in the blob store, not markup. Each scene is a folder under `assets/extra/perceive-act/<name>/` with a `main.bsx` (a single `<ScenePrompt text=".."/>` describing the character) and an `images/` set (the faces it can show; the file stem is the title the model chooses by). `<RotateScene/>` discovers the scenes on boot, plays the `initial` one, and every 8 cycles (`SceneRotation::every_cycles`) rotates to the next (sequential or random). The robot is one continuous creature: its system prompt is fixed and each scene's character is *appended* as a user turn, so it carries its memory across incarnations. The image options constrain the tool schema at runtime (via `StringEnumOptions`), so the model can only pick a title the scene actually ships.

The agent is a socket server (`agent.bsx`, shared by every version); only the head and body clients change between versions. Run every command from the workspace root. For clean per-cycle output quiet the socket plumbing with `RUST_LOG=info,beet_net=warn`, which reads like:

```
cycle 3: photo captured (100KB in 0.24s, previous cycle 1.76s)
cycle 3: surprised | "Whoa, hanging basket!" | drive lin=40 ang=-90 for 1.00s (model 1.66s)
cycle 3: acted in 0.10s (show-image 0.07s | speak-text 0.10s | drive 0.07s)
```

## Prerequisites

- The beet cli with the listed features, ie `cargo install --path crates/beet-cli --all-features` (each entry declares its requirements with `<RequireCfg>` and the command's `--features` verifies them, so a leaner install fails fast with the missing list).
- `OPENAI_API_KEY` in `.env` (loaded automatically), used by the agent. To harden the sockets without a model, set `mock:true` on the `Robot`'s streamer in `agent.bsx` (`RobotStreamer{effort:ReasoningEffort::None, mock:true}`), which cycles canned `respond-multi-modal` calls and makes no network call.
- Assets: `just beet-shared pull`, for the floor-photo fixtures, the fox model, and the perceive-act scene face images. (The website borrows the robot faces into `site/assets` through the `<StoreSync>` borrow in `site/main.bsx`; this tree is where they are owned.)
- Optional: a Kokoro server on port 9000 speaking OpenAI's audio api (`/v1/audio/speech`), for spoken audio. The heads speak through `beet_av`'s speech seam, natively by the provider their `ModelSpeechSynth` names, so without one each line is logged and skipped.

## v1: mock head and body

One process, both clients in process: the head takes the floor photos as a scripted `beet_av` camera, speaks each line through Kokoro on the default speaker and logs the chosen image, the body records the drive command. The head names a real camera or speaker by its `camera` and `speaker` props, ie `<MockHead url="ws://127.0.0.1:8338" camera="0"/>` for this machine's first camera (`beet_av` lists them by index and name).

```sh
beet --entry=examples/perceive_act/main-v1.bsx
```

## v2: wgpu fox body

Same mock head, but the body is a 3d fox in a window that drives off each command.

```sh
beet --entry=examples/perceive_act/main-v2.bsx
```

## v3: browser head

No in-process clients. A second HTTP server serves a wasm browser head that connects back over the socket, serving the webcam and the browser's own speech, both through `beet_av`'s browser backend, and a rendered face. The head capabilities ride the `web_head` feature, which today ships only in the kitchen-sink browser binary (`target/wasm/beet-full.wasm`), so build that first, then run both servers:

```sh
just build-wasm-full
beet --entry=examples/perceive_act/main-v3.bsx
```

That build is the ceiling of the browser feature range (the whole example surface, the agent runtime, the JavaScript engine), so it is far larger and slower to build than this head needs. A head-sized artifact is the obvious next narrowing: `beet build-wasm --release --cargo-package=beet-cli --bin=beet --features=web_head --out=target/wasm/beet-head.wasm`, with the two head pages' `<Wasm src>` pointed at it.

Both servers bind all interfaces, so any device on the LAN works: open `https://<this-host>:8337` (or plain `http://127.0.0.1:8337` locally) and grant camera access; the head derives the agent's socket url from the page location. The `/debug` route shows the webcam, face, and log on one page. All socket clients reconnect with exponential backoff, so the page survives an agent restart.

### Phones and the webcam secure context

Browsers expose the webcam (`navigator.mediaDevices`) only in a secure context: https, `localhost` or `127.0.0.1`. A phone opening plain `http://192.168.x.x:8337` is an insecure origin, so `take-photo` fails (with remedies in the error). Both v3 servers therefore declare a `Tls` component in their scenes (`main-v3.bsx`, `agent.bsx`): a binary with the `secure` feature serves https and wss automatically, no flags.

A self-signed certificate is generated and cached in `~/.config/beet/cache/tls` (regenerated when the machine's addresses change) and both ports serve TLS from it: open `https://<this-host>:8337` and accept the one-time warning. The head then connects back over `wss`. If its socket stays disconnected (Firefox and iOS scope certificate exceptions per port), visit `https://<this-host>:8338` once and accept there too; the landing page confirms it and the head reconnects on its own. TLS here is additive, not a lockout: plaintext `ws://` clients (the Alvik body) and loopback http (a `127.0.0.1` tab, the reload watcher) keep working on the same ports, since the self-signed cert exists to grant a secure context, not transport security. On managed platforms (lambda, ECS/Fargate) `Tls` detects the environment and goes inert, deferring to the platform TLS layer; `--tls=false` forces the same anywhere.

No phone involved? Use the serving machine's own browser at `http://127.0.0.1:8337`: loopback is plaintext-served and already a secure context (the face display and webcam run there; a phone can still be the display via `/` with the webcam machine on `/debug`).

### Firewalls

Two ports must both be reachable from the phone: `8337` (the head page it loads first) and `8338` (the socket the head connects back to). If a device can't connect while `127.0.0.1` works locally, the host firewall is dropping inbound, not beet, since both servers already bind `0.0.0.0`. With `ufw` active (default-deny inbound), open both, scoped to the LAN subnet and tcp only (least privilege, adjust `192.168.86.0/24` to your subnet):

```sh
sudo ufw allow from 192.168.86.0/24 to any port 8337 proto tcp
sudo ufw allow from 192.168.86.0/24 to any port 8338 proto tcp
```

### Real device body (optional)

Instead of the fox, an Arduino Alvik can connect as the body and drive off each heading. From the adjacent `../beet_micro/crates/beet_esp`, with the device plugged in (see that crate for toolchain and flashing details):

```sh
# 1. flash the firmware
beet flash
# 2. load the scene
beet load examples/alvik/perceive-act-body.bsx
# 3. monitor
beet monitor
```

Set the `url` in `perceive-act-body.bsx` to this host's socket server (`ws://<host>:8338`). The body drives the commanded velocity for the commanded duration and holds each `drive` reply until the step finishes, so the next photo waits for the robot to stop; cap how long any one response may drive with `max_drive_duration` on the agent's `RespondMultiModal`. Its transport reconnects with exponential backoff, so the pushed scene survives agent restarts.

The plain `ws` body carries no certificate, so a regenerated host dev cert never affects it; for an encrypted LAN link load `perceive-act-body-wss.bsx` instead (a `secure` firmware pins beet's dev public key, so a host address change still connects without a reflash).
