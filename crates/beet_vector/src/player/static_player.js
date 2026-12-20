// A static player: an inline animated svg held to its <audio>'s clock, its
// captions drawn from the audio's track, and its play and seek controls.
// Runs once for each player, its <figure> the parent of this <script>.
(() => {
	const player = document.currentScript.parentElement;
	const svg = player.querySelector("svg");
	const audio = player.querySelector("audio");
	const caption = player.querySelector("figcaption");
	const toggle = player.querySelector("button");
	const seek = player.querySelector("input[type=range]");
	// each nested <svg> keeps a SMIL clock of its own in Chromium
	const clocks = [svg, ...svg.querySelectorAll("svg")];
	// every css animation, kept from the start since a finished one is no
	// longer listed
	let animations = [];
	const keep = () => {
		animations = svg.getAnimations({ subtree: true });
		for (const animation of animations) animation.pause();
	};
	// the picture at `seconds`, SMIL or css alike
	const show = seconds => {
		for (const clock of clocks) clock.setCurrentTime(seconds);
		for (const animation of animations)
			animation.currentTime = seconds * 1000;
	};
	for (const clock of clocks) clock.pauseAnimations();
	keep();
	show(0);

	// the file's motion, the rules under its own reduced motion query, is
	// off until it is played or sought where its poster is its end or motion
	// is reduced, showing the finished picture, and a person pressing play
	// or seeking turns it on
	const motion = [];
	for (const style of svg.querySelectorAll("style"))
		for (const rule of style.sheet?.cssRules ?? [])
			if (
				rule instanceof CSSMediaRule &&
				rule.conditionText.includes("prefers-reduced-motion")
			)
				motion.push(rule);
	let moving =
		player.dataset.poster !== "end" &&
		!matchMedia("(prefers-reduced-motion: reduce)").matches;
	if (!moving) for (const rule of motion) rule.media.mediaText = "not all";
	const move = () => {
		if (moving) return;
		moving = true;
		for (const rule of motion) rule.media.mediaText = "all";
		keep();
	};

	// the time shown, eased toward the time heard while it plays, so a
	// coarse audio clock never makes the picture stutter
	let shown = 0;
	let last = 0;
	let settled = -1;
	let ticking = false;
	const tick = now => {
		const heard = audio.currentTime;
		const live = !audio.paused && audio.readyState > 2;
		shown += live && last ? ((now - last) / 1000) * audio.playbackRate : 0;
		last = now;
		const off = heard - shown;
		shown = live && Math.abs(off) < 0.15 ? shown + off * 0.05 : heard;
		show(shown);
		if (document.activeElement !== seek) seek.value = heard;
		// paused, it follows until the time heard settles, which a browser
		// may move a little after the pause
		ticking = !audio.paused || heard !== settled;
		settled = heard;
		if (ticking) requestAnimationFrame(tick);
	};
	const follow = () => {
		last = 0;
		if (!ticking) {
			ticking = true;
			requestAnimationFrame(tick);
		}
	};

	toggle.addEventListener("click", () => {
		if (!audio.paused) return audio.pause();
		move();
		audio.play().catch(error => {
			// a pause before playback began, which is no failure
			if (error.name !== "AbortError") throw error;
		});
	});
	audio.addEventListener("play", () => {
		toggle.textContent = "Pause";
		follow();
	});
	audio.addEventListener("pause", () => {
		toggle.textContent = "Play";
		follow();
	});
	audio.addEventListener("seeked", follow);
	audio.addEventListener("loadedmetadata", () => {
		seek.max = audio.duration;
	});
	seek.addEventListener("input", () => {
		move();
		audio.currentTime = seek.valueAsNumber;
	});

	// an <audio> shows no captions, so the player draws its own
	const track = audio.textTracks[0];
	if (track) {
		track.mode = "hidden";
		track.addEventListener("cuechange", () => {
			caption.textContent = Array.from(track.activeCues ?? [])
				.map(cue => cue.text)
				.join("\n");
		});
	}
})();
