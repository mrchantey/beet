// Applies the color scheme before first paint, and keeps every tab applying
// it as it changes.
//
// The scheme is the `scheme` the user's theme sets, a record their runtime
// writes. Whatever writes it copies it to `localStorage` under `PIN`, `light`
// or `dark`, absent to follow the OS, so a page applies it with one
// synchronous read before any runtime could; the copy is never read back as
// a source. A `?color-scheme=light|dark` query param pins the scheme for the
// page, mirroring the CLI `--color-scheme` flag on the terminal target, over
// the stored copy.
//
// Until the runtime boots, a `[data-color-scheme-toggle]` button shows
// whichever of its `[data-color-scheme-icon]` children names the stored
// copy; the runtime owns it from then on. A favicon link with a
// `data-dark-href` twin follows the system's scheme alone, as the browser
// chrome it sits in does.
//
// The copy changing in this tab (`PIN_EVENT` on `document`) or another (a
// `storage` event) applies again, and a change of the applied scheme, the
// OS's included, dispatches `beet-color-scheme` on `document` with the
// `scheme` as its detail. `LIGHT_SCHEME`, `DARK_SCHEME`, `PIN` and
// `PIN_EVENT` are injected by the `ColorSchemeScript` widget.
(function () {
	const root = document.documentElement;
	const media = globalThis.matchMedia("(prefers-color-scheme: dark)");

	// the page's own pin, `?color-scheme=light|dark`
	function queryScheme() {
		const value = new URLSearchParams(globalThis.location?.search).get(
			"color-scheme",
		);
		return value === "light" || value === "dark" ? value : null;
	}

	// the stored copy of the user's scheme, `null` to follow the OS or where
	// storage is denied
	function storedScheme() {
		try {
			const value = localStorage.getItem(PIN);
			return value === "light" || value === "dark" ? value : null;
		} catch {
			return null;
		}
	}

	// the browser chrome wears a pinned scheme too: each `<Head>` tint names
	// its scheme, and while the page follows the OS its media query decides
	function tint(pinned) {
		const tints = document.querySelectorAll(
			'meta[name="theme-color"][data-scheme]',
		);
		for (const meta of tints) {
			meta.dataset.media ??= meta.media;
			meta.media = !pinned
				? meta.dataset.media
				: meta.dataset.scheme === pinned
				? "all"
				: "not all";
		}
	}

	// a favicon sits in the browser's chrome, which follows the system, so it
	// follows the system too, never a pinned scheme: an icon link with a
	// `data-dark-href` twin wears it while the system is dark, a new url the
	// browser fetches and draws afresh rather than its held raster
	function followSystemIcons() {
		for (const link of document.querySelectorAll("link[rel~=icon][data-dark-href]")) {
			link.dataset.lightHref ??= link.getAttribute("href");
			const href = media.matches ? link.dataset.darkHref : link.dataset.lightHref;
			if (link.getAttribute("href") !== href) link.setAttribute("href", href);
		}
	}

	// each toggle shows the icon of the stored copy, one of the three it holds
	function labelToggles() {
		const stored = storedScheme() ?? "auto";
		for (const toggle of document.querySelectorAll("[data-color-scheme-toggle]")) {
			toggle.dataset.colorSchemeToggle = stored;
			toggle.title = `Color scheme: ${stored}`;
			for (const icon of toggle.querySelectorAll("[data-color-scheme-icon]")) {
				icon.hidden = icon.dataset.colorSchemeIcon !== stored;
			}
		}
	}

	// the scheme last applied, `null` before the first paint
	let applied = null;

	// restyle with transitions off for a frame, so a scheme change lands at
	// once everywhere rather than fading wherever a rule eases its colors
	function snap(restyle) {
		const style = document.createElement("style");
		style.textContent = "*,*::before,*::after{transition:none!important}";
		document.head.append(style);
		restyle();
		// a forced style flush, so the change resolves with transitions off
		getComputedStyle(root).color;
		requestAnimationFrame(() => style.remove());
	}

	function apply() {
		const pinned = queryScheme() ?? storedScheme();
		const scheme = pinned ?? (media.matches ? "dark" : "light");
		const restyle = () => {
			root.classList.remove(LIGHT_SCHEME, DARK_SCHEME);
			root.classList.add(scheme === "dark" ? DARK_SCHEME : LIGHT_SCHEME);
		};
		if (applied === null) restyle();
		else if (applied !== scheme) snap(restyle);
		tint(pinned);
		if (applied !== null && applied !== scheme) {
			document.dispatchEvent(
				new CustomEvent("beet-color-scheme", { detail: { scheme } }),
			);
		}
		applied = scheme;
	}

	media.addEventListener("change", () => {
		apply();
		followSystemIcons();
	});
	// this tab's runtime wrote the copy
	document.addEventListener(PIN_EVENT, apply);
	// another tab's did
	globalThis.addEventListener("storage", (event) => {
		if (event.key === null || event.key === PIN) {
			apply();
			labelToggles();
		}
	});
	document.addEventListener("DOMContentLoaded", () => {
		labelToggles();
		followSystemIcons();
	});
	apply();
})();
