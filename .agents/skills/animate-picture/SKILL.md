---
name: animate-picture
description: Make or change an animated picture in beet, ie a logo splash, an explainer or an icon that moves, by authoring it as shapes and tweens, looking at frame sheets of it, revising, then rendering the animated svg, the sound and the video. Use whenever a document holds a ShapeView, a Tween, PlayAudio or Cues, or when asked for an animation, a splash or an animated svg.
---

# Animate a picture

An animation is judged by eye, and an agent's eyes are the frame sheet. Author, look, revise, and only then render what ships. The tags, fields, formats and params are in `crates/beet_vector/README.md`, the steps as a reader takes them in `site/routes/docs/animate-a-picture.md`, and the worked example is `site/design/LogoSplash.bsx`. Read the first and the last before writing.

`<package>` below is the folder holding the document's `main.bsx`, ie `site`. A runner renders with its own build, `target/debug/beet` once `cargo-queue build -p beet-cli` has run.

## Author

1. **Write the beats first**, one line each with its length: what moves, what it means, what is heard. Show them to whoever asked before drawing where the story is theirs.
2. **Draw the end.** Every part as it stands when the animation is over, each drawn about the point it grows or turns on, under a `bx:ref` naming it.
3. **Then the start and the actions.** Give each part the state it begins in, and one `<Sequence {RunOnReady}>` holding the beats, a `<Parallel>` for what happens together. Comment each beat.
4. **A picture with settings** takes them as props, and a tween reads a prop as its `to`. A value is bound or animated, never both.

## Look

5. **The whole of it**, a sheet with a frame every few hundred milliseconds, then open the png and look:
   ```sh
   beet render <package> --document=<doc> --accept=image/png --interval=400ms --width=240 --columns=6 > sheet.png
   ```
   Keep a sheet near 1500 pixels wide, since a larger one is scaled down before it is seen.
6. **Each frame against its beat.** Is every part where the beats say, attached to what it belongs to, inside the view and the right color? Is the first frame what should show before anything has happened, and the last the finished picture?
7. **The instants that go wrong**, large: either side of each beat's end, the peak of an overshoot, and the middle of a turn, by `--time`, repeated for several. Between two frames a part can pass through another, which a wide interval never shows.
8. **Both schemes**, `--color-scheme=dark` too, where its paints are tokens.

## Revise

9. Change the document, never the output, and draw the same sheet again to compare. Move one thing at a time: when a beat feels wrong its length is wrong more often than its ease.
10. **An error names its cause.** A refused bake names the action that waits, a refused field its address. A sheet refused for want of a font needs a `<FontFace>` in the package.

## Hear

11. The sound is measured, then listened to. Its words and their times are `--accept=text/vtt`, its length and level the mix down's:
    ```sh
    beet render <package> --document=<doc> --accept=audio/wav > mix.wav
    ffmpeg -hide_banner -i mix.wav -af volumedetect -f null - 2>&1 | grep _volume
    ```
    A peak at `0.0 dB` is clipping. To hear it as a runtime plays it use the `audio-rig` skill, never the operator's speakers.

## Render

12. **Declare what ships** in the package's entry, `<AnimatedSvgDerivation/>`, `<AudioMixDerivation/>` and `<VideoDerivation/>`, sounds before what plays them, and run the package's route holding `<Derive/>`. For a file outside a package:
    ```sh
    beet render <package> --document=<doc> --accept=image/svg+xml > picture.svg
    beet export-video <package> --document=<doc> --output=picture.mp4
    ```
13. **Look at what ships**, not only at frames: the svg or its page in a browser, played to its end with a clean console, and a frame or two pulled from the mp4 with `ffmpeg -ss <time> -i picture.mp4 -frames:v 1 frame.png`.
14. **`beet check <package>`** is clean of stale files. Derived files under `site/assets` are untracked, and reach the bucket by the operator's `just site-shared push`.
15. **Show the person** the sheet beside the finished file, and say which beats changed.
