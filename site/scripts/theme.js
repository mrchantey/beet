// The site theme as the logo designer draws it: the palettes the server
// derived (`<ThemeData/>`), and the tones a key the designer changes seeds.
//
// A key the designer has not changed reads the server's tones, so only a
// changed key loads the color maths: the Material color utilities, the
// library beet's own `Theme` mirrors, from `assets/vendor`. That file is a
// site asset rather than source, fetched once from
// https://esm.sh/@material/material-color-utilities@0.3.0/es2022/material-color-utilities.bundle.mjs
//
// A classic script defining the one global `BeetTheme`.
const BeetTheme = (() => {
	/** The palettes, each named by the `Theme` field keying it. */
	const PALETTES = [
		"primary",
		"secondary",
		"tertiary",
		"neutral_light",
		"neutral_dark",
		"neutral_variant",
		"error",
	];
	const LIBRARY = "/assets/vendor/material-color-utilities.js";
	let library = null;

	/** The server's theme: its `keys` and `tones`. */
	function server() {
		const element = document.getElementById("beet-theme");
		if (!element) throw new Error("the page carries no `<ThemeData/>`");
		return JSON.parse(element.textContent);
	}

	/** Each palette's key color as a lowercase hex, the server's. */
	function keys() {
		const theme = server();
		return Object.fromEntries(
			PALETTES.map(palette => [palette, theme.keys[palette].toLowerCase()]),
		);
	}

	/**
	 * Every tone of each palette `keys` seeds, the server's where a key is
	 * the server's own, so the color maths loads only for a changed key.
	 */
	async function tones(keys) {
		const theme = server();
		const changed = PALETTES.filter(palette => keys[palette] !== theme.keys[palette].toLowerCase());
		if (!changed.length) return theme.tones;
		library ??= import(LIBRARY);
		const { argbFromHex, Hct, hexFromArgb, TonalPalette } = await library;
		const computed = { ...theme.tones };
		for (const palette of changed) {
			// a key holds its own hue and chroma, as beet's `Theme` derives it
			const ramp = TonalPalette.fromHct(Hct.fromInt(argbFromHex(keys[palette])));
			computed[palette] = Array.from({ length: 101 }, (_, tone) => hexFromArgb(ramp.tone(tone)));
		}
		return computed;
	}

	return { PALETTES, server, keys, tones };
})();
