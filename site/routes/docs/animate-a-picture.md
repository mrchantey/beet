+++
title = "How to animate a picture"
description = "Draw a picture, move it over time, look at it before anyone else does, give it a sound, and put it on a page or in a video."

[RouteMeta]
visibility = "unlisted"
+++

# How to animate a picture

This guide shows you how to take a picture from a still drawing to an animation with a sound, playing on a web page and exported as a video. You need the `beet` binary (`cargo install --locked beet-cli`), any TrueType font, and `ffmpeg` if you want the video. What a timeline is, and why one authored picture plays in so many places, is on the [Timelines](/docs/timelines) page.

## Set up the package

Make a directory with this entry in it, and put your font at `fonts/FiraSans-Bold.ttf`, or change the line that names it:

```jsx
<!-- main.bsx -->
<CallOnReady {(CliServer, HttpServer)}>
<Router>
	<!-- the verbs this guide runs -->
	<Route path="render" {RenderPackage}/>
	<Route path="export-video" {ExportVideo}/>
	<Route path="derive" {ExchangeSequence}><Derive/></Route>
	<!-- the face a picture's text, and a sheet's labels, are set in -->
	<FontFace family="Fira Sans" src=["fonts/FiraSans-Bold.ttf"]/>
	<!-- the files `beet derive` writes: a sound, then what a page plays -->
	<ToneDerivation folder="assets/sprout" name="pop" pitch=660 duration="150ms"/>
	<AnimatedSvgDerivation src="pictures/sprout.bsx" folder="assets/sprout" animation=SvgAnimation::Css/>
	<AudioMixDerivation src="pictures/sprout.bsx" folder="assets/sprout"/>
	<!-- the pages -->
	<Route path="assets" {AssetsFolder{src:"assets"}}/>
	<RoutesFolder src="routes"/>
</Router>
</CallOnReady>
```

## Draw it still

Draw the picture as it should look when it is finished. Every shape is centered on its own origin and scales and turns about it, so draw a part that grows with its base at the origin, then move it into place:

```jsx
<!-- pictures/sprout.bsx -->
<ShapeView size=[200, 200]>
	<GroupShape bx:ref="sprout" {Transform{translation: [0, 60, 0]}}>
		<PathShape data="M0 0 L0 -80"
			{Stroke{paint: "#4a7c3a", width: 8, cap: StrokeCap::Round}}/>
		<EllipseShape bx:ref="left" half_size=[26, 12]
			{(Transform{translation: [-26, -60, 0]}, Fill{paint: "#6aa84f"})}/>
		<EllipseShape bx:ref="right" half_size=[26, 12]
			{(Transform{translation: [26, -60, 0]}, Fill{paint: "#6aa84f"})}/>
	</GroupShape>
</ShapeView>
```

Look at it:

```sh
beet render . --document=pictures/sprout.bsx --accept=image/png --width=400 > still.png
```

## Move it

Give each part the state it starts in, here a scale of nothing, and add the actions that bring it to the finished drawing. A `<Tween>` changes one value of the entity its `ActionOf` names, `<Sequence>` runs its children one after another and `<Parallel>` all at once:

```jsx
<!-- pictures/sprout.bsx -->
<ShapeView size=[200, 200]>
	<GroupShape bx:ref="sprout" {Transform{translation: [0, 60, 0], scale: [0, 0, 1]}}>
		<PathShape data="M0 0 L0 -80"
			{Stroke{paint: "#4a7c3a", width: 8, cap: StrokeCap::Round}}/>
		<EllipseShape bx:ref="left" half_size=[26, 12]
			{(Transform{translation: [-26, -60, 0]}, Fill{paint: "#6aa84f"})}/>
		<EllipseShape bx:ref="right" half_size=[26, 12]
			{(Transform{translation: [26, -60, 0]}, Fill{paint: "#6aa84f"})}/>
	</GroupShape>
</ShapeView>

<Sequence {RunOnReady}>
	<Tween field="Transform.scale" to=[1, 1, 1] duration="600ms" ease=EaseFunction::BackOut {ActionOf($entity:sprout)}/>
	<Parallel>
		<Tween field="Fill.paint" to="#e69138" duration="400ms" {ActionOf($entity:left)}/>
		<Tween field="Fill.paint" to="#e69138" duration="400ms" {ActionOf($entity:right)}/>
	</Parallel>
	<Tween field="Transform.rotation:z" by=360 duration="800ms" {ActionOf($entity:sprout)}/>
</Sequence>
```

If you want a part to turn further than half way round, tween `Transform.rotation:z` in degrees as above, since a tween of the whole rotation takes the shortest way.

## Look, then revise

Draw the whole animation as one sheet of frames, each labeled with its time:

```sh
beet render . --document=pictures/sprout.bsx --accept=image/png --interval=300ms --width=240 > sheet.png
```

When a frame looks wrong, draw that instant large, or several of them, then edit the document and look again:

```sh
beet render . --document=pictures/sprout.bsx --accept=image/png --time=450ms > frame.png
beet render . --document=pictures/sprout.bsx --accept=image/png --time=550ms --time=600ms --time=650ms > landing.png
```

## Give it a sound

The entry already declares a short tone, `pop`. Write it:

```sh
beet derive
```

Play it as the leaves turn, by adding one line as the first child of the `<Parallel>`:

```jsx
		<PlayAudio src="assets/sprout/pop.wav"/>
```

If you have a recording of your own, put the wav in the package and name it instead. If the sound is someone speaking, caption it with `{Cues{src: "assets/sprout/line.vtt"}}` on the same tag.

## Put it on a page

Derive again, now that the picture has its motion and its sound, which writes the animated svg and the sound a page plays:

```sh
beet derive
```

Then name the document and the folder in a page:

```jsx
<!-- routes/index.bsx -->
<article>
	<h1>Sprout</h1>
	<StaticPlayer src="pictures/sprout.bsx" folder="assets/sprout"/>
</article>
```

Serve it and press play. The page needs no wasm and no build step:

```sh
beet --server=http
```

Derive again whenever the document changes. If you forget, `beet check` names each file that is out of date.

## Take it elsewhere

For a file that plays on its own, write the animated svg, or export a video with the sound in it:

```sh
beet render . --document=pictures/sprout.bsx --accept=image/svg+xml > sprout.svg
beet export-video . --document=pictures/sprout.bsx --width=1080 --height=1080
```

If the svg goes inline on a page with a theme, add `--svg-animation=css`, whose paints follow the theme's tones. Every shape, action, field and format is listed in the [vector crate's README](https://docs.rs/beet_vector).
