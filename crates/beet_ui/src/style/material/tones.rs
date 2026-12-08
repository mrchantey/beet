//! The tone tokens: each a palette's color at one tone, declared on `:root`
//! by the cascade from the scope's [`ThemeTones`].
//!
//! Each tone token is a field of [`ThemeTones`], its palette's
//! [name](ThemePalette::name) then the tone, so its css variable is the name
//! that address gives it ([`CssVariable::of_field`](crate::style::CssVariable::of_field)), ie
//! `--org-beet-ui-themeTones-neutral_light-94`, which no
//! [`FormatVariables`](crate::style::FormatVariables) touches in any build: a
//! script or a drawn file written against one build reads the same on every
//! other.
#![cfg_attr(rustfmt, rustfmt_skip)]
use crate::{prelude::*, style::CssTokenMap};
use beet_core::prelude::*;


pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(Primary0)
		.insert(Primary10)
		.insert(Primary20)
		.insert(Primary30)
		.insert(Primary40)
		.insert(Primary50)
		.insert(Primary60)
		.insert(Primary70)
		.insert(Primary80)
		.insert(Primary90)
		.insert(Primary95)
		.insert(Primary99)
		.insert(Primary100)

		.insert(Secondary0)
		.insert(Secondary10)
		.insert(Secondary20)
		.insert(Secondary30)
		.insert(Secondary40)
		.insert(Secondary50)
		.insert(Secondary60)
		.insert(Secondary70)
		.insert(Secondary80)
		.insert(Secondary90)
		.insert(Secondary95)
		.insert(Secondary99)
		.insert(Secondary100)

		.insert(Tertiary0)
		.insert(Tertiary10)
		.insert(Tertiary20)
		.insert(Tertiary30)
		.insert(Tertiary40)
		.insert(Tertiary50)
		.insert(Tertiary60)
		.insert(Tertiary70)
		.insert(Tertiary80)
		.insert(Tertiary90)
		.insert(Tertiary95)
		.insert(Tertiary99)
		.insert(Tertiary100)

		.insert(NeutralLight0)
		.insert(NeutralLight8)
		.insert(NeutralLight10)
		.insert(NeutralLight20)
		.insert(NeutralLight30)
		.insert(NeutralLight40)
		.insert(NeutralLight50)
		.insert(NeutralLight60)
		.insert(NeutralLight70)
		.insert(NeutralLight80)
		.insert(NeutralLight90)
		.insert(NeutralLight94)
		.insert(NeutralLight95)
		.insert(NeutralLight99)
		.insert(NeutralLight100)

		.insert(NeutralDark0)
		.insert(NeutralDark8)
		.insert(NeutralDark10)
		.insert(NeutralDark20)
		.insert(NeutralDark30)
		.insert(NeutralDark40)
		.insert(NeutralDark50)
		.insert(NeutralDark60)
		.insert(NeutralDark70)
		.insert(NeutralDark80)
		.insert(NeutralDark90)
		.insert(NeutralDark94)
		.insert(NeutralDark95)
		.insert(NeutralDark99)
		.insert(NeutralDark100)

		.insert(NeutralVariant0)
		.insert(NeutralVariant10)
		.insert(NeutralVariant20)
		.insert(NeutralVariant30)
		.insert(NeutralVariant40)
		.insert(NeutralVariant50)
		.insert(NeutralVariant60)
		.insert(NeutralVariant70)
		.insert(NeutralVariant80)
		.insert(NeutralVariant90)
		.insert(NeutralVariant95)
		.insert(NeutralVariant99)
		.insert(NeutralVariant100)

		.insert(Error0)
		.insert(Error10)
		.insert(Error20)
		.insert(Error30)
		.insert(Error40)
		.insert(Error50)
		.insert(Error60)
		.insert(Error70)
		.insert(Error80)
		.insert(Error90)
		.insert(Error95)
		.insert(Error99)
		.insert(Error100)
}

// ── Primary ───────────────────────────────────────────────────────────────────

css_variable!(Primary0, Color, record = ThemeTones, field = "primary.[0]");
css_variable!(Primary10, Color, record = ThemeTones, field = "primary.[10]");
css_variable!(Primary20, Color, record = ThemeTones, field = "primary.[20]");
css_variable!(Primary30, Color, record = ThemeTones, field = "primary.[30]");
css_variable!(Primary40, Color, record = ThemeTones, field = "primary.[40]");
css_variable!(Primary50, Color, record = ThemeTones, field = "primary.[50]");
css_variable!(Primary60, Color, record = ThemeTones, field = "primary.[60]");
css_variable!(Primary70, Color, record = ThemeTones, field = "primary.[70]");
css_variable!(Primary80, Color, record = ThemeTones, field = "primary.[80]");
css_variable!(Primary90, Color, record = ThemeTones, field = "primary.[90]");
css_variable!(Primary95, Color, record = ThemeTones, field = "primary.[95]");
css_variable!(Primary99, Color, record = ThemeTones, field = "primary.[99]");
css_variable!(Primary100, Color, record = ThemeTones, field = "primary.[100]");

// ── Secondary ─────────────────────────────────────────────────────────────────

css_variable!(Secondary0, Color, record = ThemeTones, field = "secondary.[0]");
css_variable!(Secondary10, Color, record = ThemeTones, field = "secondary.[10]");
css_variable!(Secondary20, Color, record = ThemeTones, field = "secondary.[20]");
css_variable!(Secondary30, Color, record = ThemeTones, field = "secondary.[30]");
css_variable!(Secondary40, Color, record = ThemeTones, field = "secondary.[40]");
css_variable!(Secondary50, Color, record = ThemeTones, field = "secondary.[50]");
css_variable!(Secondary60, Color, record = ThemeTones, field = "secondary.[60]");
css_variable!(Secondary70, Color, record = ThemeTones, field = "secondary.[70]");
css_variable!(Secondary80, Color, record = ThemeTones, field = "secondary.[80]");
css_variable!(Secondary90, Color, record = ThemeTones, field = "secondary.[90]");
css_variable!(Secondary95, Color, record = ThemeTones, field = "secondary.[95]");
css_variable!(Secondary99, Color, record = ThemeTones, field = "secondary.[99]");
css_variable!(Secondary100, Color, record = ThemeTones, field = "secondary.[100]");

// ── Tertiary ──────────────────────────────────────────────────────────────────

css_variable!(Tertiary0, Color, record = ThemeTones, field = "tertiary.[0]");
css_variable!(Tertiary10, Color, record = ThemeTones, field = "tertiary.[10]");
css_variable!(Tertiary20, Color, record = ThemeTones, field = "tertiary.[20]");
css_variable!(Tertiary30, Color, record = ThemeTones, field = "tertiary.[30]");
css_variable!(Tertiary40, Color, record = ThemeTones, field = "tertiary.[40]");
css_variable!(Tertiary50, Color, record = ThemeTones, field = "tertiary.[50]");
css_variable!(Tertiary60, Color, record = ThemeTones, field = "tertiary.[60]");
css_variable!(Tertiary70, Color, record = ThemeTones, field = "tertiary.[70]");
css_variable!(Tertiary80, Color, record = ThemeTones, field = "tertiary.[80]");
css_variable!(Tertiary90, Color, record = ThemeTones, field = "tertiary.[90]");
css_variable!(Tertiary95, Color, record = ThemeTones, field = "tertiary.[95]");
css_variable!(Tertiary99, Color, record = ThemeTones, field = "tertiary.[99]");
css_variable!(Tertiary100, Color, record = ThemeTones, field = "tertiary.[100]");

// ── Neutral, light ───────────────────────────────────────────────────────────

css_variable!(NeutralLight0, Color, record = ThemeTones, field = "neutral_light.[0]");
css_variable!(NeutralLight8, Color, record = ThemeTones, field = "neutral_light.[8]");
css_variable!(NeutralLight10, Color, record = ThemeTones, field = "neutral_light.[10]");
css_variable!(NeutralLight20, Color, record = ThemeTones, field = "neutral_light.[20]");
css_variable!(NeutralLight30, Color, record = ThemeTones, field = "neutral_light.[30]");
css_variable!(NeutralLight40, Color, record = ThemeTones, field = "neutral_light.[40]");
css_variable!(NeutralLight50, Color, record = ThemeTones, field = "neutral_light.[50]");
css_variable!(NeutralLight60, Color, record = ThemeTones, field = "neutral_light.[60]");
css_variable!(NeutralLight70, Color, record = ThemeTones, field = "neutral_light.[70]");
css_variable!(NeutralLight80, Color, record = ThemeTones, field = "neutral_light.[80]");
css_variable!(NeutralLight90, Color, record = ThemeTones, field = "neutral_light.[90]");
css_variable!(NeutralLight94, Color, record = ThemeTones, field = "neutral_light.[94]");
css_variable!(NeutralLight95, Color, record = ThemeTones, field = "neutral_light.[95]");
css_variable!(NeutralLight99, Color, record = ThemeTones, field = "neutral_light.[99]");
css_variable!(NeutralLight100, Color, record = ThemeTones, field = "neutral_light.[100]");

// ── Neutral, dark ────────────────────────────────────────────────────────────

css_variable!(NeutralDark0, Color, record = ThemeTones, field = "neutral_dark.[0]");
css_variable!(NeutralDark8, Color, record = ThemeTones, field = "neutral_dark.[8]");
css_variable!(NeutralDark10, Color, record = ThemeTones, field = "neutral_dark.[10]");
css_variable!(NeutralDark20, Color, record = ThemeTones, field = "neutral_dark.[20]");
css_variable!(NeutralDark30, Color, record = ThemeTones, field = "neutral_dark.[30]");
css_variable!(NeutralDark40, Color, record = ThemeTones, field = "neutral_dark.[40]");
css_variable!(NeutralDark50, Color, record = ThemeTones, field = "neutral_dark.[50]");
css_variable!(NeutralDark60, Color, record = ThemeTones, field = "neutral_dark.[60]");
css_variable!(NeutralDark70, Color, record = ThemeTones, field = "neutral_dark.[70]");
css_variable!(NeutralDark80, Color, record = ThemeTones, field = "neutral_dark.[80]");
css_variable!(NeutralDark90, Color, record = ThemeTones, field = "neutral_dark.[90]");
css_variable!(NeutralDark94, Color, record = ThemeTones, field = "neutral_dark.[94]");
css_variable!(NeutralDark95, Color, record = ThemeTones, field = "neutral_dark.[95]");
css_variable!(NeutralDark99, Color, record = ThemeTones, field = "neutral_dark.[99]");
css_variable!(NeutralDark100, Color, record = ThemeTones, field = "neutral_dark.[100]");

// ── NeutralVariant ────────────────────────────────────────────────────────────

css_variable!(NeutralVariant0, Color, record = ThemeTones, field = "neutral_variant.[0]");
css_variable!(NeutralVariant10, Color, record = ThemeTones, field = "neutral_variant.[10]");
css_variable!(NeutralVariant20, Color, record = ThemeTones, field = "neutral_variant.[20]");
css_variable!(NeutralVariant30, Color, record = ThemeTones, field = "neutral_variant.[30]");
css_variable!(NeutralVariant40, Color, record = ThemeTones, field = "neutral_variant.[40]");
css_variable!(NeutralVariant50, Color, record = ThemeTones, field = "neutral_variant.[50]");
css_variable!(NeutralVariant60, Color, record = ThemeTones, field = "neutral_variant.[60]");
css_variable!(NeutralVariant70, Color, record = ThemeTones, field = "neutral_variant.[70]");
css_variable!(NeutralVariant80, Color, record = ThemeTones, field = "neutral_variant.[80]");
css_variable!(NeutralVariant90, Color, record = ThemeTones, field = "neutral_variant.[90]");
css_variable!(NeutralVariant95, Color, record = ThemeTones, field = "neutral_variant.[95]");
css_variable!(NeutralVariant99, Color, record = ThemeTones, field = "neutral_variant.[99]");
css_variable!(NeutralVariant100, Color, record = ThemeTones, field = "neutral_variant.[100]");

// ── Error ─────────────────────────────────────────────────────────────────────

css_variable!(Error0, Color, record = ThemeTones, field = "error.[0]");
css_variable!(Error10, Color, record = ThemeTones, field = "error.[10]");
css_variable!(Error20, Color, record = ThemeTones, field = "error.[20]");
css_variable!(Error30, Color, record = ThemeTones, field = "error.[30]");
css_variable!(Error40, Color, record = ThemeTones, field = "error.[40]");
css_variable!(Error50, Color, record = ThemeTones, field = "error.[50]");
css_variable!(Error60, Color, record = ThemeTones, field = "error.[60]");
css_variable!(Error70, Color, record = ThemeTones, field = "error.[70]");
css_variable!(Error80, Color, record = ThemeTones, field = "error.[80]");
css_variable!(Error90, Color, record = ThemeTones, field = "error.[90]");
css_variable!(Error95, Color, record = ThemeTones, field = "error.[95]");
css_variable!(Error99, Color, record = ThemeTones, field = "error.[99]");
css_variable!(Error100, Color, record = ThemeTones, field = "error.[100]");
