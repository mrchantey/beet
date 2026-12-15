// The beet logo, generated from a handful of parameters.
//
// Three beets cut from one arrangement of nine lines, three in each direction
// of a triangular grid: horizontal (`y`), rising (`n`, ie `/`) and falling
// (`p`, ie `\`). Every beet edge lies on one of these lines, so neighboring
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
// Lengths are in grid units, the distance between neighboring horizontal lines.
//
// A drawing script (`DrawingScript` in beet_action) defining the one global
// `BeetLogo`, whose `svg` and `files` each take
// `input = { props, fills, mode, ThemeTones }`. `props` is a design whole,
// shaped by the fields of `design/Logo.bsx`, which hold every default: the
// script holds none. `mode` is the scheme `svg` draws, `light`, `dark` or
// `auto` (its default), wearing the light tones and the dark ones where the
// user prefers a dark scheme. The logo designer page loads it with
// `<script src>`, `design/Logo.bsx` draws its props with it as a
// `<ScriptPicture>`, and the entry's `<ScriptDerivation>` runs `files` over the
// published design, handed the `ThemeTones` resource, to write the files it
// answers into `assets/logo`.
const BeetLogo = (() => {
	/**
	 * The palettes a part can take its color from. `neutral` is split per mode
	 * as the site's is, the light scheme's cream and the dark scheme's ink.
	 */
	const PALETTES = ["primary", "secondary", "tertiary", "neutral", "neutral_variant", "error"];

	/** The colored parts, each a palette and a tone per mode in `props.colors`. */
	const PARTS = ["left", "right", "bottom", "stem", "background"];

	/**
	 * The design `props` as the drawing reads it, one flat set of knobs: the
	 * reach is the chamfer where the design keeps the beets identical, and
	 * each part's palette and tones are `<part>Palette`, `<part>ToneLight` and
	 * `<part>ToneDark`.
	 */
	function knobs(props) {
		const { framing, beets, stem, colors, style } = props;
		const flat = {
			rotation: framing.rotation,
			zoom: framing.zoom,
			gap: beets.gap,
			chamfer: beets.chamfer,
			reach: beets.reach === "identical" ? beets.chamfer : beets.reach.own.length,
			round: beets.round,
			stemAt: stem.height,
			stemDepth: stem.depth,
			stemAngle: stem.angle,
			stemSpread: stem.spread,
			stemInner: stem.inner,
			stemOuter: stem.outer,
			stemTip: stem.tip,
			stemFlat: stem.flat,
			backgroundOpacity: colors.background_opacity,
			gradient: colors.gradient,
			stroke: style.stroke,
			stripes: style.stripes,
			stripeFill: style.stripe_fill,
			padding: style.padding,
		};
		for (const part of PARTS) {
			flat[`${part}Palette`] = colors[part].palette;
			flat[`${part}ToneLight`] = colors[part].tone_light;
			flat[`${part}ToneDark`] = colors[part].tone_dark;
		}
		return flat;
	}

	/**
	 * The color `part` of the design `input.props` wears in `mode`, shifted
	 * `shift` tones, from `input.ThemeTones` (see [`paint`]).
	 */
	function color(input, part, mode, shift = 0) {
		return paint(knobs(input.props), input, part, mode, shift);
	}

	/**
	 * The color `part` of the knobs `p` wears in `mode`, shifted `shift`
	 * tones, from `input.ThemeTones`, every tone of each palette
	 * (`ThemeTones.primary[40]`) as a `<Theme>` derives them: its hex, or
	 * where `input.fills` is `variables`, the tone's css variable with the hex
	 * as its fallback, `var(--org-beet-ui-themeTones-primary-40,#006C4F)`: the
	 * NSID of beet's `ThemeTones`, the palette and the tone, every separator a
	 * hyphen.
	 */
	function paint(p, input, part, mode, shift = 0) {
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
		const { chamfer, reach } = params;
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

	/** Polygons for every beet and the stem of the knobs `p`, turned `rotation` about the center. */
	function geometry(p) {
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
	 * The logo the design `input.props` describes as an svg document, in the
	 * scheme `input.mode`, `auto` where it names none (see [`draw`]).
	 */
	function svg(input, options) {
		return draw(knobs(input.props), input, input.mode ?? "auto", options);
	}

	/**
	 * The logo the knobs `p` describe as an svg document in `mode`, colored
	 * from `input.ThemeTones` (see [`paint`]). In `auto` mode every paint is its
	 * light color, restyled to its dark one by an embedded
	 * `prefers-color-scheme` rule, so one file follows the user, ie a favicon.
	 */
	function draw(p, input, mode, { tight = true, squareFit = false } = {}) {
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
		const auto = mode === "auto";
		const variables = input.fills === "variables";
		const darkRules = [];
		const slotted = (slot, property, part, shift = 0) => {
			const light = paint(p, input, part, auto ? "light" : mode, shift);
			const painted = variables ? `style="${property}:${light}"` : `${property}="${light}"`;
			if (!auto) return painted;
			const important = variables ? "!important" : "";
			darkRules.push(`.beet-${slot}{${property}:${paint(p, input, part, "dark", shift)}${important}}`);
			return `${painted} class="beet-${slot}"`;
		};
		const fill = (slot, part) =>
			p.stroke > 0
				? `fill="none" ${slotted(slot, "stroke", part)} stroke-width="${round(p.stroke)}" stroke-linejoin="round"`
				: slotted(slot, "fill", part);
		const clipped = p.stripes > 0 ? ` clip-path="url(#beet-stripes)"` : "";
		// a beet with a gradient fills from its own, top to bottom
		const gradients = p.gradient === 0
			? ""
			: beets
					.map(
						beet => `
		<linearGradient id="beet-${beet.id}-gradient" x1="0" y1="0" x2="0" y2="1">
			<stop offset="0" ${slotted(`${beet.id}-from`, "stop-color", beet.id)}/>
			<stop offset="1" ${slotted(`${beet.id}-to`, "stop-color", beet.id, p.gradient)}/>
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
	<rect id="background" ${square} ${slotted("background", "fill", "background")} fill-opacity="${p.backgroundOpacity}"/>`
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
	 * Transparent logo artwork and the unpadded tab sources of the design
	 * `input.props`, by file name, each in the scheme its name says, `logo.svg`
	 * and `tab-light.svg` following the user's. The entry's
	 * `<ScriptDerivation>` supplies the `ThemeTones` resource. With `variables`
	 * fills, only the light and dark artwork a page places inline, the rest
	 * being shown where no page's variables reach.
	 */
	function files(input) {
		const published = { ...knobs(input.props), backgroundOpacity: 0 };
		const tab = { ...published, zoom: 1, padding: 0 };
		if (input.fills === "variables") {
			return {
				"logo-light.svg": draw(published, input, "light"),
				"logo-dark.svg": draw(published, input, "dark"),
			};
		}
		return {
			"logo.svg": draw(published, input, "auto"),
			"logo-light.svg": draw(published, input, "light"),
			"logo-dark.svg": draw(published, input, "dark"),
			"tab-light.svg": draw(tab, input, "auto", { squareFit: true }),
			"tab-dark.svg": draw(tab, input, "dark", { squareFit: true }),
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

	return { PALETTES, PARTS, color, svg, files };
})();
