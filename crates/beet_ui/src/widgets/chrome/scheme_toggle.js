{
	// The click of a `ColorSchemeToggle`, on every tier: sets the scheme after
	// the one its user set of the nearest theme, auto, light then dark, auto
	// being none set.
	const theme = target.user("Theme");
	const next = { undefined: "Light", Light: "Dark" }[
		await theme.get_field("scheme")
	];
	if (next) await theme.set_field("scheme", next);
	else await theme.unset_field("scheme");
}
