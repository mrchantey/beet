// The logo designer on `docs/design/logo`: a control per knob of the design
// `design/Logo.bsx` declares and per theme key, starting from the published
// design the package serves, a live preview, and favorites kept in the browser's
// `preferences` document as entities, each a `Name` and a `Logo`: a scene
// body in localStorage laid out as the `LocalStorageStore` named
// `preferences` lays out `scene.json` (the key `store:preferences:<path>`,
// the value base64), so a wasm runtime reads it as an ordinary store file.
//
// Every element built here is a clone of one of the page's `data-prototype`
// widgets, so the page decides every class and this script names none.
(async () => {
	const { PALETTES, PARTS, color, svg } = BeetLogo;
	const NAME = "org.beet.vnd.bevyecs#name";
	const LOGO = "org.beet.site#logo";
	// favorites the standalone designer kept, adopted once
	const LEGACY_FAVORITES = "beet-logo-favorites";
	// the favorites' document, a scene body
	const SCENE = "store:preferences:scene.json";

	/** the favorites' document, empty when absent or unreadable */
	function readScene() {
		try {
			const raw = localStorage.getItem(SCENE);
			const bytes = Uint8Array.from(atob(raw ?? ""), char => char.charCodeAt(0));
			const body = JSON.parse(new TextDecoder().decode(bytes));
			if (body && typeof body === "object") {
				body.entities ??= {};
				return body;
			}
		} catch { /* an unreadable document reads as empty */ }
		return { $type: "org.beet.scene#body", entities: {} };
	}

	/** write the favorites' document */
	function writeScene(body) {
		try {
			let binary = "";
			for (const byte of new TextEncoder().encode(JSON.stringify(body, null, "\t"))) {
				binary += String.fromCharCode(byte);
			}
			localStorage.setItem(SCENE, btoa(binary));
		} catch (err) {
			console.warn("favorites not stored:", err);
		}
	}

	const range = (min, max, step) => ({ type: "range", min, max, step });
	const select = options => ({ type: "select", options });
	/** a part's tone in the current mode, its output a swatch of the color */
	const tone = part => ({
		...range(0, 100, 1),
		param: () => `${part}Tone${params.mode === "dark" ? "Dark" : "Light"}`,
		swatch: part,
	});
	// knobs by group, each bound to the param of its name unless it says otherwise
	const GROUPS = {
		Framing: {
			rotation: range(-180, 180, 1),

			zoom: { ...range(0.5, 1.5, 0.01), label: "Zoom" },
		},
		Beets: {
			gap: range(0, 0.5, 0.005),
			chamfer: range(0, 0.6, 0.005),
			identical: { type: "checkbox" },
			reach: range(0, 0.8, 0.005),
			round: range(0, 0.2, 0.005),
		},
		Stem: {
			stemAt: range(0, 1, 0.01),
			stemDepth: range(-0.3, 0.6, 0.005),
			stemAngle: range(-90, 90, 1),
			stemSpread: range(0, 120, 1),
			stemInner: range(0, 0.6, 0.005),
			stemOuter: range(0, 1.2, 0.005),
			stemTip: range(0, 1.4, 0.005),
			stemFlat: range(0, 1, 0.01),
		},
		Colors: {
			mode: select(["light", "dark"]),
			leftPalette: select(PALETTES),
			leftTone: tone("left"),
			rightPalette: select(PALETTES),
			rightTone: tone("right"),
			bottomPalette: select(PALETTES),
			bottomTone: tone("bottom"),
			stemPalette: select(PALETTES),
			stemTone: tone("stem"),
			backgroundPalette: select(PALETTES),
			backgroundTone: tone("background"),
			backgroundOpacity: range(0, 1, 0.01),
			gradient: range(-50, 50, 1),
		},
		// the theme's key colors, changing one recomputes its palette
		Theme: Object.fromEntries(BeetTheme.PALETTES.map(key => [key, { type: "color" }])),
		Style: {
			stroke: range(0, 0.1, 0.002),
			stripes: range(0, 30, 1),
			stripeFill: range(0.05, 0.95, 0.01),
			padding: range(0, 0.6, 0.01),
		},
	};

	/** the design `props` as this page's knobs, one flat object */
	function flatten(props) {
		const { framing, beets, stem, colors, style } = props;
		const identical = beets.reach === "identical";
		const flat = {
			...framing,
			gap: beets.gap,
			chamfer: beets.chamfer,
			identical,
			reach: identical ? beets.chamfer : beets.reach.own.length,
			round: beets.round,
			...Object.fromEntries(Object.entries(stem).map(([key, value]) => [`stem${key[0].toUpperCase()}${key.slice(1)}`, value])),
			backgroundOpacity: colors.background_opacity,
			gradient: colors.gradient,
			stroke: style.stroke,
			stripes: style.stripes,
			stripeFill: style.stripe_fill,
			padding: style.padding,
		};
		flat.stemAt = flat.stemHeight;
		delete flat.stemHeight;
		for (const part of PARTS) {
			flat[`${part}Palette`] = colors[part].palette;
			flat[`${part}ToneLight`] = colors[part].tone_light;
			flat[`${part}ToneDark`] = colors[part].tone_dark;
		}
		return flat;
	}

	/** this page's knobs `values` as a design, the shape `design/Logo.bsx` declares */
	function design(values) {
		return {
			framing: { rotation: values.rotation, zoom: values.zoom },
			beets: {
				gap: values.gap,
				chamfer: values.chamfer,
				reach: values.identical ? "identical" : { own: { length: values.reach } },
				round: values.round,
			},
			stem: {
				height: values.stemAt,
				depth: values.stemDepth,
				angle: values.stemAngle,
				spread: values.stemSpread,
				inner: values.stemInner,
				outer: values.stemOuter,
				tip: values.stemTip,
				flat: values.stemFlat,
			},
			colors: {
				...Object.fromEntries(PARTS.map(part => [part, {
					palette: values[`${part}Palette`],
					tone_light: values[`${part}ToneLight`],
					tone_dark: values[`${part}ToneDark`],
				}])),
				background_opacity: values.backgroundOpacity,
				gradient: values.gradient,
			},
			style: {
				stroke: values.stroke,
				stripes: values.stripes,
				stripe_fill: values.stripeFill,
				padding: values.padding,
			},
		};
	}

	// the published design the package serves, worn in the page's scheme and
	// the user's theme
	const published = await fetch("/package/design/logo/default.json").then(res => res.json());
	const DEFAULTS = {
		...flatten(published.value),
		mode: document.documentElement.classList.contains("dark-scheme") ? "dark" : "light",
		...BeetTheme.keys(),
	};
	const params = { ...DEFAULTS, ...fromHash() };
	// the tones the current keys seed, the server's until a key changes
	let tones = BeetTheme.server().tones;
	/** the knobs `values` as a drawing's input, in their scheme and the current tones */
	const drawing = values => ({ props: design(values), mode: values.mode, ThemeTones: tones });
	// the favorite last loaded or saved, `null` for none
	let current = null;
	// renders in flight, so only the latest one draws
	let rendering = 0;

	const element = id => document.getElementById(`logo-${id}`);
	const [framing, controls, preview, variants, changed, changedError, saveButton, favoriteList, note] = [
		"framing",
		"controls",
		"preview",
		"variants",
		"changed",
		"changed-error",
		"save",
		"favorites",
		"note",
	].map(element);
	const prototypes = element("prototypes");
	/** a fresh copy of the page's prototype `name` */
	function prototype(name) {
		const copy = prototypes.querySelector(`[data-prototype="${name}"]`).cloneNode(true);
		copy.removeAttribute("data-prototype");
		return copy;
	}
	const knobs = [];

	// build a fieldset per group, a row per knob: its label and its control. A
	// range is a slider field, its slider and the number to type, and a color
	// a color field, whose picker is the input; the rest are the input itself.
	for (const [group, specs] of Object.entries(GROUPS)) {
		const fieldset = prototype("group");
		fieldset.querySelector("legend").textContent = group;
		for (const [name, spec] of Object.entries(specs)) {
			const control = prototype(spec.type);
			const input = control.matches("input, select") ? control : control.querySelector(`input[type=${spec.type}]`);
			if (spec.type === "select") input.append(...spec.options.map(option => new Option(option, option)));
			input.id = `logo-knob-${name}`;
			const value = spec.type === "range" ? control.querySelector("input[type=number]") : null;
			if (value) {
				for (const bounded of [input, value]) Object.assign(bounded, { min: spec.min, max: spec.max, step: spec.step });
				value.ariaLabel = `${spec.label ?? name} value`;
			}
			const knob = { name, spec, input, value, param: spec.param ?? (() => name) };
			input.oninput = () => {
				params[knob.param()] = { range: Number(input.value), checkbox: input.checked }[input.type] ?? input.value;
				render();
			};
			// a value mid edit, ie empty, waits for a number
			if (value) value.oninput = () => {
				if (!inRange(value.valueAsNumber, spec)) return;
				params[knob.param()] = value.valueAsNumber;
				render();
			};
			knobs.push(knob);
			const row = prototype("knob");
			Object.assign(row.querySelector("label"), { htmlFor: input.id, textContent: spec.label ?? name });
			row.append(control);
			fieldset.append(row);
		}
		(group === "Framing" ? framing : controls).append(fieldset);
	}

	const variantsByMode = ["light", "dark"].map(mode => {
		const row = prototype("variant-row");
		row.firstElementChild.textContent = mode === "light" ? "Light" : "Dark";
		const cells = [...row.querySelectorAll("[data-variant]")].map(art => ({
			art,
			image: art.querySelector("img"),
			transparent: art.dataset.variant === "transparent",
		}));
		variants.append(row);
		return { mode, cells };
	});

	/** recompute the tones for the current keys, then draw */
	async function render() {
		const ticket = ++rendering;
		const keys = Object.fromEntries(BeetTheme.PALETTES.map(key => [key, params[key]]));
		try {
			const derived = await BeetTheme.tones(keys);
			if (ticket !== rendering) return;
			tones = derived;
			note.hidden = true;
		} catch (err) {
			if (ticket !== rendering) return;
			note.textContent = `A changed key needs the color library, which failed to load: ${err.message}`;
			note.hidden = false;
		}
		draw();
	}

	function draw() {
		// the control being typed in keeps its text, so the cursor stays put
		const show = (control, value) => {
			if (control && control !== document.activeElement) control.value = value;
		};
		for (const { spec, input, value: field, param } of knobs) {
			const value = params[param()];
			show(input, value);
			input.checked = value === true;
			show(field, value);
			// a tone's value is a swatch, titled with the color it resolves to
			if (spec.swatch) {
				field.style.background = field.title = color(drawing(params), spec.swatch, params.mode);
				field.style.color = value < 50 ? "#fff" : "#000";
			}
		}
		// identical beets reach as far as they cut
		const reach = knobs.find(knob => knob.name === "reach");
		reach.input.disabled = reach.value.disabled = params.identical;
		if (params.identical) reach.input.value = reach.value.value = params.chamfer;
		// keep room for the zero-gap outline so a wider gap reads as smaller beets
		preview.innerHTML = svg(drawing(params), { tight: false });
		for (const { mode, cells } of variantsByMode) {
			const art = imageSource({ ...params, mode, backgroundOpacity: 0 });
			const background = color(drawing(params), "background", mode);
			for (const cell of cells) {
				cell.image.src = art;
				if (!cell.transparent) cell.art.style.backgroundColor = background;
			}
		}
		const diff = Object.fromEntries(Object.entries(params).filter(([key, value]) => value !== DEFAULTS[key]));
		// leave the text alone while it is being edited, so the cursor stays put
		if (document.activeElement !== changed) changed.value = JSON.stringify(diff, null, 1);
		history.replaceState(null, "", `#${new URLSearchParams(diff)}`);
		const dirty = current !== null && JSON.stringify(favorites()[current]) !== JSON.stringify(params);
		saveButton.disabled = current === null;
		saveButton.textContent = current === null ? "Save" : `Save "${current}"${dirty ? " *" : ""}`;
	}


	/** The logo as an image, so each SVG's IDs stay local to it. */
	function imageSource(values) {
		return `data:image/svg+xml,${encodeURIComponent(svg(drawing(values)))}`;
	}

	/** favorites by name, in the order they were saved */
	function favorites() {
		return Object.fromEntries(
			Object.values(readScene().entities)
				.filter(entity => LOGO in entity)
				.map(entity => [entity[NAME], entity[LOGO]]),
		);
	}

	/** store `saved` as the favorites, leaving every other entity be */
	function storeFavorites(saved) {
		const body = readScene();
		const others = Object.values(body.entities).filter(entity => !(LOGO in entity));
		const logos = Object.entries(saved).map(([name, values]) => ({ [NAME]: name, [LOGO]: values }));
		body.entities = Object.fromEntries([...others, ...logos].map((entity, i) => [String(i), entity]));
		writeScene(body);
		// another tab hears the write as a `storage` event, this one here
		renderFavorites();
		draw();
	}

	function renderFavorites() {
		const saved = favorites();
		favoriteList.replaceChildren(
			...Object.entries(saved).map(([name, values]) => {
				// worn in the page's scheme, as the preview is
				values = { ...DEFAULTS, ...known(values), mode: params.mode };
				const item = prototype("favorite");
				const load = prototype(name === current ? "favorite-current" : "favorite-load");
				const image = prototype("favorite-thumbnail");
				image.src = imageSource(values);
				load.append(image, name);
				load.onclick = () => {
					// knobs added since the save take their defaults, removed ones drop
					Object.assign(params, values);
					current = name;
					renderFavorites();
					render();
				};
				const remove = prototype("favorite-delete");
				remove.title = remove.ariaLabel = `Delete "${name}"`;
				remove.onclick = () => {
					if (!confirm(`Delete "${name}"?`)) return;
					delete saved[name];
					if (current === name) current = null;
					storeFavorites(saved);
				};
				item.append(load, remove);
				return item;
			}),
		);
	}

	function save(name) {
		current = name;
		storeFavorites({ ...favorites(), [name]: { ...params } });
	}

	function inRange(value, { min, max }) {
		return Number.isFinite(value) && value >= min && value <= max;
	}

	/** only the entries of `values` that are still knobs */
	function known(values) {
		return Object.fromEntries(Object.entries(values).filter(([key, value]) => {
			if (key === "zoom") return inRange(value, GROUPS.Framing.zoom);
			return key in DEFAULTS;
		}));
	}

	/** params changed from the defaults, as carried in the url hash */
	function fromHash() {
		return known(Object.fromEntries(
			[...new URLSearchParams(location.hash.slice(1))]
				.filter(([key]) => key in DEFAULTS)
				.map(([key, value]) => [key, { number: Number(value), boolean: value === "true" }[typeof DEFAULTS[key]] ?? value]),
		));
	}

	// an edit that parses to an object loads, anything else is flagged and ignored
	changed.oninput = () => {
		let edited;
		try {
			edited = JSON.parse(changed.value || "{}");
		} catch { /* flagged below */ }
		const valid = edited !== null && typeof edited === "object" && !Array.isArray(edited);
		changedError.hidden = valid;
		if (!valid) return;
		Object.assign(params, DEFAULTS, known(edited));
		render();
	};
	// tidy the text once editing ends
	changed.onblur = () => {
		changedError.hidden = true;
		draw();
	};
	element("swap").onclick = () => {
		const swapped = { primary: "secondary", secondary: "primary" };
		for (const part of PARTS) {
			const key = `${part}Palette`;
			params[key] = swapped[params[key]] ?? params[key];
		}
		render();
	};
	element("reset").onclick = () => {
		Object.assign(params, DEFAULTS);
		current = null;
		renderFavorites();
		render();
	};
	saveButton.onclick = () => current !== null && save(current);
	element("save-as").onclick = () => {
		const name = prompt("Save as", current ?? "")?.trim();
		if (!name) return;
		if (name !== current && name in favorites() && !confirm(`Replace "${name}"?`)) return;
		save(name);
	};
	element("download").onclick = () => {
		const link = document.createElement("a");
		link.href = URL.createObjectURL(new Blob([svg(drawing(params))], { type: "image/svg+xml" }));
		link.download = "beet-logo.svg";
		link.click();
		URL.revokeObjectURL(link.href);
	};
	// a favorite saved here or in another tab
	globalThis.addEventListener("storage", event => {
		if (event.key !== null && event.key !== SCENE) return;
		renderFavorites();
		draw();
	});
	// the logo wears the page's scheme as the page changes it
	document.addEventListener("beet-color-scheme", ({ detail: { scheme } }) => {
		DEFAULTS.mode = params.mode = scheme;
		renderFavorites();
		render();
	});

	// adopt the standalone designer's favorites, then forget them
	try {
		const legacy = JSON.parse(localStorage.getItem(LEGACY_FAVORITES) ?? "null");
		if (legacy) {
			const adopted = Object.fromEntries(
				Object.entries(legacy).map(([name, values]) => [name, known(values)]),
			);
			storeFavorites({ ...adopted, ...favorites() });
			localStorage.removeItem(LEGACY_FAVORITES);
		}
	} catch { /* nothing to adopt */ }
	renderFavorites();
	render();
})();
