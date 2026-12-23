// A sticker drawn from two knobs: a regular polygon of `sides` corners,
// filled in `hue`.
//
// A drawing script (`DrawingScript` in beet_action) defining the one global
// `Sticker`, whose `svg` takes `input = { props }`, `props` a design shaped
// by the fields of `Sticker.bsx`, which hold every default: the script holds
// none.
const Sticker = (() => {
	/** The sticker the design `input.props` describes, as an svg document. */
	function svg(input) {
		const { sides, hue } = input.props;
		const corners = Array.from({ length: sides }, (_, index) => {
			const angle = (2 * Math.PI * index) / sides - Math.PI / 2;
			return `${round(50 + 40 * Math.cos(angle))},${round(50 + 40 * Math.sin(angle))}`;
		});
		return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><polygon points="${corners.join(" ")}" fill="hsl(${hue} 70% 50%)"/></svg>`;
	}

	const round = value => Math.round(value * 100) / 100;

	return { svg };
})();
