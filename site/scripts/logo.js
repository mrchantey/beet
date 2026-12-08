// The beet logo, generated from a handful of parameters.
//
// Three beets cut from one arrangement of nine lines, three in each direction
// of a triangular grid: horizontal (`y`), rising (`n`, ie `/`) and falling
// (`p`, ie `\`). Every beet edge lies on one of these lines, so neighbouring
// beets share their geometry by construction, and at `gap = 0` they tessellate
// perfectly into one large triangle. Its centroid centers the image on both axes.
// Each beet is a triangle with one sharp corner and its other two cut to the
// same depth, so it mirrors about the axis through that corner for any
// parameters. A stem grows from the right beet's outer edge.
//
// Colors are Material tones of the theme's palettes: every colored part
// picks a palette and a tone per mode, read from the tones the site's
// `<Theme>` derives, so the logo holds no color of its own.
//
// Lengths are in grid units, the distance between neighbouring horizontal lines.
//
// A drawing script (`DrawingScript` in beet_action) defining the one global
// `BeetLogo`, whose `svg` and `files` each take
// `input = { props, fills, ThemeTones }`:
// the logo designer page loads it with `<script src>`, and the entry's
// `<ScriptDerivation>` runs `files`, handed the `ThemeTones` resource, to write
// the files it answers into `assets/logo`.
const BeetLogo = (() => {
	/** Every knob the logo has. */
	const DEFAULTS = {
		// the channel between neighbouring beets, 0 tessellates perfectly
		gap: 0.15,
		// the depth of the left and right beets' cuts, the right beet reaching this
		// far past the grid so its neighbours' lines cut its corners
		chamfer: 0.26,
		// ties `reach` to `chamfer`, so the three beets are identical
		identical: true,
		// how far the left and bottom beets reach left past the grid, which is
		// also the depth of the bottom beet's cuts, one of them filled by the left
		// beet's tip. The hand drawn original reaches further than it cuts.
		reach: 0.39,
		// corner rounding radius
		round: 0.04,
		// where the stem grows from, 0 to 1 down the right beet's outer edge
		stemAt: 0.55,
		// how far inside the beet's edge the stem's two sides converge
		stemDepth: 0,
		// stem rotation from square to the edge in degrees, positive turning upward
		stemAngle: 30,
		// angle between the stem's two sides, in degrees
		stemSpread: 50,
		// distance from the convergence point to the stem's base
		stemInner: 0.04,
		// distance from the convergence point to the stem's shoulders
		stemOuter: 0.475,
		// distance from the convergence point to the stem's tip
		stemTip: 0.555,
		// how much of the tip is cut flat, 0 pointed, 1 square across the
		// shoulders
		stemFlat: 0,
		// turns the whole logo about its center, in degrees clockwise
		rotation: 0,
		// magnification relative to the fitted artwork
		zoom: 0.85,
		// outline width, 0 for solid fills
		stroke: 0,
		// horizontal stripes across the whole logo, 0 for none
		stripes: 0,
		// the filled fraction of each stripe
		stripeFill: 0.6,
		// `light` or `dark`, choosing which of each part's two tones it wears, or
		// `auto`, wearing the light ones and the dark ones where the viewer
		// prefers a dark scheme
		mode: "light",
		// each colored part's palette and its tone in each mode: the beets three
		// tones of primary, light to dark from right to left to bottom, the stem
		// secondary and the background the site's `Background` role
		leftPalette: "primary",
		leftToneLight: 43,
		leftToneDark: 60,
		rightPalette: "primary",
		rightToneLight: 65,
		rightToneDark: 90,
		bottomPalette: "primary",
		bottomToneLight: 24,
		bottomToneDark: 45,
		stemPalette: "secondary",
		stemToneLight: 52,
		stemToneDark: 65,
		backgroundPalette: "neutral",
		backgroundToneLight: 94,
		backgroundToneDark: 8,
		// background opacity, 0 for transparent
		backgroundOpacity: 1,
		// tones each beet shifts by from its top to its bottom, 0 for flat
		gradient: 0,
		// space around the logo
		padding: 0.08,
	};

	/**
	 * The palettes a part can take its color from. `neutral` is split per mode
	 * as the site's is, the light scheme's cream and the dark scheme's ink.
	 */
	const PALETTES = ["primary", "secondary", "tertiary", "neutral", "neutral_variant", "error"];

	/** The colored parts, each with a palette and a tone per mode in [`DEFAULTS`]. */
	const PARTS = ["left", "right", "bottom", "stem", "background"];

	/**
	 * The color `part` of `input.props` wears in `mode`, shifted `shift`
	 * tones, from `input.ThemeTones`, every tone of each palette
	 * (`ThemeTones.primary[40]`) as a `<Theme>` derives them: its hex, or
	 * where `input.fills` is `variables`, the tone's css variable with the hex
	 * as its fallback, `var(--org-beet-ui-themeTones-primary-40,#006C4F)`: the
	 * NSID of beet's `ThemeTones`, the palette and the tone, every separator a
	 * hyphen.
	 */
	function color(input, part, mode, shift = 0) {
		const p = { ...DEFAULTS, ...input.props };
		const tones = input.ThemeTones;
		const dark = mode === "dark";
		const name = p[`${part}Palette`];
		const palette = name === "neutral" ? (dark ? "neutral_dark" : "neutral_light") : name;
		const tone = Math.round(Math.min(100, Math.max(0, p[`${part}Tone${dark ? "Dark" : "Light"}`] + shift)));
		const hex = tones[palette][tone];
		return input.fills === "variables" ? `var(--org-beet-ui-themeTones-${palette}-${tone},${hex})` : hex;
	}

	/**
	 * The line arrangement: each line is an axis from [`AXES`] and the value that
	 * axis holds along it. Moving a line moves every beet edge lying on it.
	 */
	function lines(params) {
		const { chamfer } = params;
		const reach = params.identical ? chamfer : params.reach;
		return {
			// horizontal
			top: ["y", -1],
			middle: ["y", 0],
			bottom: ["y", 1],
			// rising
			riseLeft: ["n", -1 - reach + chamfer],
			riseMiddle: ["n", 0],
			riseRight: ["n", 1],
			// falling
			fallLeft: ["p", -reach],
			fallMiddle: ["p", 1 - chamfer],
			fallRight: ["p", 1 + chamfer],
		};
	}

	/**
	 * Each beet is the region on one side of each of its bounding lines:
	 * `[line, side]` where side `1` keeps the larger values and `-1` the smaller.
	 */
	const BEETS = [
		{
			id: "left",
			bounds: [
				["top", 1],
				["fallLeft", 1],
				["riseMiddle", -1],
				// cut corners
				["riseLeft", 1],
				["fallMiddle", -1],
			],
		},
		{
			id: "right",
			bounds: [
				["middle", -1],
				["riseMiddle", 1],
				["fallRight", -1],
				// cut corners
				["top", 1],
				["riseRight", -1],
			],
		},
		{
			id: "bottom",
			bounds: [
				["middle", 1],
				["fallLeft", 1],
				["riseRight", -1],
				// the corner the left beet's tip fills
				["riseMiddle", 1],
				// cut corner
				["bottom", -1],
			],
		},
	];

	/**
	 * Each axis as the unit normal it measures along, so offsetting a line by `d`
	 * moves it a perpendicular distance `d`. `n - p = y` at every point.
	 */
	const AXES = {
		y: [0, 1],
		p: [Math.sqrt(3) / 2, -1 / 2],
		n: [Math.sqrt(3) / 2, 1 / 2],
	};

	/** Polygons for every beet and the stem, turned `rotation` about the center. */
	function geometry(params = {}) {
		const p = { ...DEFAULTS, ...params };
		const named = lines(p);
		const beets = BEETS.map(beet => ({
			id: beet.id,
			points: beet.bounds.reduce(
				(polygon, [name, side]) => {
					const [axis, at] = named[name];
					// insetting every edge by half the gap opens the channels
					return clip(polygon, AXES[axis], at + (side * p.gap) / 2, side);
				},
				// a polygon comfortably larger than any beet
				[[-9, -9], [9, -9], [9, 9], [-9, 9]],
			),
		}));
		const top = named.top[1], left = named.fallLeft[1], right = named.riseRight[1];
		const triangle = [
			solve(AXES.y, top, AXES.p, left),
			solve(AXES.y, top, AXES.n, right),
			solve(AXES.p, left, AXES.n, right),
		];
		const center = mul(triangle.reduce(add), 1 / 3);
		const turn = point => add(center, rotate(sub(point, center), p.rotation));
		const turnShape = shape => ({ ...shape, points: shape.points.map(turn) });
		return { beets: beets.map(turnShape), stem: turnShape(stem(p, named)), triangle: triangle.map(turn), center };
	}

	/**
	 * The logo `input.props` describe as an svg document, colored from
	 * `input.ThemeTones` (see [`color`]). In `auto` mode every paint is its
	 * light color, restyled to its dark one by an embedded
	 * `prefers-color-scheme` rule, so one file follows the viewer, ie a favicon.
	 */
	function svg(input, { tight = true, squareFit = false } = {}) {
		const p = { ...DEFAULTS, ...input.props };
		const drawn = { ...input, props: p };
		const { beets, stem, center } = geometry(p);
		// The loose preview leaves room for the zero-gap outline around the same pivot.
		const framed = tight ? [...beets, stem] : [...beets, stem, ...geometry({ ...p, gap: 0 }).beets];
		const points = framed.flatMap(shape => shape.points);
		// Fit at the green midpoint to keep the standard logo's zoom independent of its crop center.
		const fit = squareFit ? boundsMidpoint(points) : [center[0], greenMidpoint(beets, p.round)];
		const baseSize = fittedSize(fit, points, p.padding + p.stroke);
		const size = baseSize / p.zoom;
		const [minX, minY] = sub(squareFit ? fit : center, [size / 2, size / 2]);

		// each paint a slot with its color per mode, its attribute the light one
		// where the mode is auto. A variable is no presentation attribute's
		// value, so variable fills are a `style`, which a dark rule outranks
		// only as `!important`.
		const auto = p.mode === "auto";
		const variables = input.fills === "variables";
		const darkRules = [];
		const paint = (slot, property, part, shift = 0) => {
			const light = color(drawn, part, auto ? "light" : p.mode, shift);
			const painted = variables ? `style="${property}:${light}"` : `${property}="${light}"`;
			if (!auto) return painted;
			const important = variables ? "!important" : "";
			darkRules.push(`.beet-${slot}{${property}:${color(drawn, part, "dark", shift)}${important}}`);
			return `${painted} class="beet-${slot}"`;
		};
		const fill = (slot, part) =>
			p.stroke > 0
				? `fill="none" ${paint(slot, "stroke", part)} stroke-width="${round(p.stroke)}" stroke-linejoin="round"`
				: paint(slot, "fill", part);
		const clipped = p.stripes > 0 ? ` clip-path="url(#beet-stripes)"` : "";
		// a beet with a gradient fills from its own, top to bottom
		const gradients = p.gradient === 0
			? ""
			: beets
					.map(
						beet => `
		<linearGradient id="beet-${beet.id}-gradient" x1="0" y1="0" x2="0" y2="1">
			<stop offset="0" ${paint(`${beet.id}-from`, "stop-color", beet.id)}/>
			<stop offset="1" ${paint(`${beet.id}-to`, "stop-color", beet.id, p.gradient)}/>
		</linearGradient>`,
					)
					.join("");
		const beetPaths = beets
			.map(beet => {
				const painted = p.gradient === 0
					? fill(beet.id, beet.id)
					: p.stroke > 0
					? `fill="none" stroke="url(#beet-${beet.id}-gradient)" stroke-width="${round(p.stroke)}" stroke-linejoin="round"`
					: `fill="url(#beet-${beet.id}-gradient)"`;
				return `\t\t<path id="beet-${beet.id}" d="${pathData(beet.points, p.round)}" ${painted}/>`;
			})
			.join("\n");
		const square = [["x", minX], ["y", minY], ["width", size], ["height", size]]
			.map(([key, value]) => `${key}="${value}"`)
			.join(" ");
		const background = p.backgroundOpacity > 0
			? `
	<rect id="background" ${square} ${paint("background", "fill", "background")} fill-opacity="${p.backgroundOpacity}"/>`
			: "";
		const stemPath = `<path id="stem" d="${pathData(stem.points, p.round)}" ${fill("stem", "stem")}${clipped}/>`;
		const style = darkRules.length
			? `
	<style>@media (prefers-color-scheme: dark){${darkRules.join("")}}</style>`
			: "";

		return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${[minX, minY, size, size].join(" ")}">${style}
	<defs>${gradients}${stripeMask(p, fit[0] - baseSize / 2, fit[1] - baseSize / 2, baseSize, baseSize)}
	</defs>${background}
	<g id="beets"${clipped}>
${beetPaths}
	</g>
	${stemPath}
</svg>
`;
	}

	/**
	 * Transparent logo artwork and the unpadded tab sources of `input.props`,
	 * by file name. The entry's `<ScriptDerivation>` supplies the `ThemeTones`
	 * resource. With `variables` fills, only the light and dark artwork a page
	 * places inline, the rest being shown where no page's variables reach.
	 */
	function files(input) {
		const published = { ...input.props, backgroundOpacity: 0 };
		const tab = { ...published, zoom: 1, padding: 0 };
		const draw = (props, options) => svg({ ...input, props }, options);
		if (input.fills === "variables") {
			return {
				"logo-light.svg": draw({ ...published, mode: "light" }),
				"logo-dark.svg": draw({ ...published, mode: "dark" }),
			};
		}
		return {
			"logo.svg": draw({ ...published, mode: "auto" }),
			"logo-light.svg": draw({ ...published, mode: "light" }),
			"logo-dark.svg": draw({ ...published, mode: "dark" }),
			"tab-light.svg": draw({ ...tab, mode: "auto" }, { squareFit: true }),
			"tab-dark.svg": draw({ ...tab, mode: "dark" }, { squareFit: true }),
		};
	}

	// ---- the stem ----

	/**
	 * A wedge between two rays from a point on (or inside) the right beet's outer
	 * edge, cut square at `stemInner` and pointed from `stemOuter` to `stemTip`,
	 * the point cut `stemFlat` of the way back to the shoulders. The point
	 * follows the edge as the gap moves it.
	 */
	function stem(p, named) {
		// the outer edge runs between the top line and the rising right line
		const edge = AXES.p;
		const edgeAt = named.fallRight[1];
		const start = solve(edge, edgeAt, AXES.y, named.top[1]);
		const end = solve(edge, edgeAt, AXES.n, named.riseRight[1]);
		const origin = add(lerp(start, end, p.stemAt), mul(edge, -(p.gap / 2 + p.stemDepth)));
		// svg's y points down, so turning upward is turning counterclockwise
		const heading = rotate(edge, -p.stemAngle);
		const ray = (degrees, radius) => add(origin, mul(rotate(heading, degrees), radius));
		const half = p.stemSpread / 2;
		const [left, tip, right] = [ray(-half, p.stemOuter), ray(0, p.stemTip), ray(half, p.stemOuter)];
		// a flat tip is two corners, each `stemFlat` of the way from the tip to
		// its shoulder
		const point = p.stemFlat > 0 ? [lerp(tip, left, p.stemFlat), lerp(tip, right, p.stemFlat)] : [tip];
		return {
			id: "stem",
			points: [ray(-half, p.stemInner), left, ...point, right, ray(half, p.stemInner)],
		};
	}

	// ---- svg helpers ----

	function stripeMask(p, x, y, width, height) {
		if (p.stripes <= 0) return "";
		const band = height / p.stripes;
		const rects = Array.from(
			{ length: p.stripes },
			(_, i) =>
				`\t\t\t<rect x="${round(x)}" y="${round(y + i * band)}" width="${round(width)}" height="${round(band * p.stripeFill)}"/>`,
		).join("\n");
		return `
		<clipPath id="beet-stripes">
${rects}
		</clipPath>`;
	}

	/** A corner, with the entry and exit points of its optional quadratic curve. */
	function corners(points, radius) {
		return points.map((point, index) => {
			const prev = points[(index + points.length - 1) % points.length];
			const next = points[(index + 1) % points.length];
			// never round past half an edge
			const cut = Math.min(radius, dist(point, prev) / 2, dist(point, next) / 2);
			return cut > 0 ? [point, toward(point, prev, cut), toward(point, next, cut)] : [point];
		});
	}

	/** A closed path, each corner rounded by up to `radius` where it is nonzero. */
	function pathData(points, radius) {
		const segment = ([point, start, end]) => start ? `${fmt(start)} Q${fmt(point)} ${fmt(end)}` : fmt(point);
		return `M${corners(points, radius).map(segment).join(" L")} Z`;
	}

	/** The midpoint of the drawn beet paths' vertical extent, excluding the stem. */
	function greenMidpoint(beets, radius) {
		const heights = beets.flatMap(({ points }) => corners(points, radius).flatMap(([point, start, end]) => {
			const peak = round(point[1]);
			if (!start) return [peak];
			const from = round(start[1]), to = round(end[1]);
			// A quadratic may peak inside the curve rather than at an endpoint.
			const t = (from - peak) / (from - 2 * peak + to);
			return t > 0 && t < 1 ? [from, to, (1 - t) ** 2 * from + 2 * (1 - t) * t * peak + t ** 2 * to] : [from, to];
		}));
		return (Math.min(...heights) + Math.max(...heights)) / 2;
	}

	/** Midpoint of the artwork's horizontal and vertical bounds. */
	function boundsMidpoint(points) {
		return [0, 1].map(axis => {
			const coordinates = points.map(point => point[axis]);
			return (Math.min(...coordinates) + Math.max(...coordinates)) / 2;
		});
	}

	/** Side length of the smallest padded square around `center` holding every point. */
	function fittedSize(center, points, pad) {
		const half = Math.max(...points.flatMap(point => sub(point, center).map(Math.abs))) + pad;
		return Math.ceil(half * 1000) / 500;
	}

	// ---- geometry helpers ----


	/** Keeps the part of a convex polygon where `side * (normal . point - at) >= 0`. */
	function clip(polygon, normal, at, side) {
		const inside = point => side * (dot(normal, point) - at) >= 0;
		return polygon.flatMap((point, i) => {
			const next = polygon[(i + 1) % polygon.length];
			const kept = inside(point) ? [point] : [];
			if (inside(point) === inside(next)) return kept;
			// the edge crosses the line, keep the crossing too
			const t = (at - dot(normal, point)) / (dot(normal, next) - dot(normal, point));
			return [...kept, lerp(point, next, t)];
		});
	}

	/** The point on both lines `a . point = atA` and `b . point = atB`. */
	function solve(a, atA, b, atB) {
		const det = cross(a, b);
		return [(atA * b[1] - atB * a[1]) / det, (a[0] * atB - b[0] * atA) / det];
	}

	const add = (a, b) => [a[0] + b[0], a[1] + b[1]];
	const sub = (a, b) => [a[0] - b[0], a[1] - b[1]];
	const mul = (a, scalar) => [a[0] * scalar, a[1] * scalar];
	const dot = (a, b) => a[0] * b[0] + a[1] * b[1];
	const cross = (a, b) => a[0] * b[1] - a[1] * b[0];
	const dist = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1]);
	const lerp = (a, b, t) => add(a, mul(sub(b, a), t));
	/** `distance` along the segment from `from` to `to` */
	const toward = (from, to, distance) => lerp(from, to, distance / dist(from, to));
	function rotate(vector, degrees) {
		const angle = (degrees * Math.PI) / 180;
		const [cos, sin] = [Math.cos(angle), Math.sin(angle)];
		return [vector[0] * cos - vector[1] * sin, vector[0] * sin + vector[1] * cos];
	}
	const round = value => Math.round(value * 1000) / 1000;
	const fmt = point => `${round(point[0])},${round(point[1])}`;

	return { DEFAULTS, PALETTES, PARTS, color, geometry, svg, files };
})();
