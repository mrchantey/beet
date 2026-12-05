//! The tone tokens: each a palette's color at one tone, declared on `:root`
//! by the cascade from the scope's [`ThemeTones`].
//!
//! Every tone variable has one public css name, `--tone-<palette>-<n>`, the
//! palette's [name](ThemePalette::name) with underscores as hyphens, ie
//! `--tone-neutral-light-94`, which no
//! [`FormatVariables`](crate::style::FormatVariables) touches in any build: a
//! script, a stored override or a drawn file written against one build reads
//! the same on every other.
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

css_variable!(Primary0, Color, public = "tone-primary-0");
css_variable!(Primary10, Color, public = "tone-primary-10");
css_variable!(Primary20, Color, public = "tone-primary-20");
css_variable!(Primary30, Color, public = "tone-primary-30");
css_variable!(Primary40, Color, public = "tone-primary-40");
css_variable!(Primary50, Color, public = "tone-primary-50");
css_variable!(Primary60, Color, public = "tone-primary-60");
css_variable!(Primary70, Color, public = "tone-primary-70");
css_variable!(Primary80, Color, public = "tone-primary-80");
css_variable!(Primary90, Color, public = "tone-primary-90");
css_variable!(Primary95, Color, public = "tone-primary-95");
css_variable!(Primary99, Color, public = "tone-primary-99");
css_variable!(Primary100, Color, public = "tone-primary-100");

// ── Secondary ─────────────────────────────────────────────────────────────────

css_variable!(Secondary0, Color, public = "tone-secondary-0");
css_variable!(Secondary10, Color, public = "tone-secondary-10");
css_variable!(Secondary20, Color, public = "tone-secondary-20");
css_variable!(Secondary30, Color, public = "tone-secondary-30");
css_variable!(Secondary40, Color, public = "tone-secondary-40");
css_variable!(Secondary50, Color, public = "tone-secondary-50");
css_variable!(Secondary60, Color, public = "tone-secondary-60");
css_variable!(Secondary70, Color, public = "tone-secondary-70");
css_variable!(Secondary80, Color, public = "tone-secondary-80");
css_variable!(Secondary90, Color, public = "tone-secondary-90");
css_variable!(Secondary95, Color, public = "tone-secondary-95");
css_variable!(Secondary99, Color, public = "tone-secondary-99");
css_variable!(Secondary100, Color, public = "tone-secondary-100");

// ── Tertiary ──────────────────────────────────────────────────────────────────

css_variable!(Tertiary0, Color, public = "tone-tertiary-0");
css_variable!(Tertiary10, Color, public = "tone-tertiary-10");
css_variable!(Tertiary20, Color, public = "tone-tertiary-20");
css_variable!(Tertiary30, Color, public = "tone-tertiary-30");
css_variable!(Tertiary40, Color, public = "tone-tertiary-40");
css_variable!(Tertiary50, Color, public = "tone-tertiary-50");
css_variable!(Tertiary60, Color, public = "tone-tertiary-60");
css_variable!(Tertiary70, Color, public = "tone-tertiary-70");
css_variable!(Tertiary80, Color, public = "tone-tertiary-80");
css_variable!(Tertiary90, Color, public = "tone-tertiary-90");
css_variable!(Tertiary95, Color, public = "tone-tertiary-95");
css_variable!(Tertiary99, Color, public = "tone-tertiary-99");
css_variable!(Tertiary100, Color, public = "tone-tertiary-100");

// ── Neutral, light ───────────────────────────────────────────────────────────

css_variable!(NeutralLight0, Color, public = "tone-neutral-light-0");
css_variable!(NeutralLight8, Color, public = "tone-neutral-light-8");
css_variable!(NeutralLight10, Color, public = "tone-neutral-light-10");
css_variable!(NeutralLight20, Color, public = "tone-neutral-light-20");
css_variable!(NeutralLight30, Color, public = "tone-neutral-light-30");
css_variable!(NeutralLight40, Color, public = "tone-neutral-light-40");
css_variable!(NeutralLight50, Color, public = "tone-neutral-light-50");
css_variable!(NeutralLight60, Color, public = "tone-neutral-light-60");
css_variable!(NeutralLight70, Color, public = "tone-neutral-light-70");
css_variable!(NeutralLight80, Color, public = "tone-neutral-light-80");
css_variable!(NeutralLight90, Color, public = "tone-neutral-light-90");
css_variable!(NeutralLight94, Color, public = "tone-neutral-light-94");
css_variable!(NeutralLight95, Color, public = "tone-neutral-light-95");
css_variable!(NeutralLight99, Color, public = "tone-neutral-light-99");
css_variable!(NeutralLight100, Color, public = "tone-neutral-light-100");

// ── Neutral, dark ────────────────────────────────────────────────────────────

css_variable!(NeutralDark0, Color, public = "tone-neutral-dark-0");
css_variable!(NeutralDark8, Color, public = "tone-neutral-dark-8");
css_variable!(NeutralDark10, Color, public = "tone-neutral-dark-10");
css_variable!(NeutralDark20, Color, public = "tone-neutral-dark-20");
css_variable!(NeutralDark30, Color, public = "tone-neutral-dark-30");
css_variable!(NeutralDark40, Color, public = "tone-neutral-dark-40");
css_variable!(NeutralDark50, Color, public = "tone-neutral-dark-50");
css_variable!(NeutralDark60, Color, public = "tone-neutral-dark-60");
css_variable!(NeutralDark70, Color, public = "tone-neutral-dark-70");
css_variable!(NeutralDark80, Color, public = "tone-neutral-dark-80");
css_variable!(NeutralDark90, Color, public = "tone-neutral-dark-90");
css_variable!(NeutralDark94, Color, public = "tone-neutral-dark-94");
css_variable!(NeutralDark95, Color, public = "tone-neutral-dark-95");
css_variable!(NeutralDark99, Color, public = "tone-neutral-dark-99");
css_variable!(NeutralDark100, Color, public = "tone-neutral-dark-100");

// ── NeutralVariant ────────────────────────────────────────────────────────────

css_variable!(NeutralVariant0, Color, public = "tone-neutral-variant-0");
css_variable!(NeutralVariant10, Color, public = "tone-neutral-variant-10");
css_variable!(NeutralVariant20, Color, public = "tone-neutral-variant-20");
css_variable!(NeutralVariant30, Color, public = "tone-neutral-variant-30");
css_variable!(NeutralVariant40, Color, public = "tone-neutral-variant-40");
css_variable!(NeutralVariant50, Color, public = "tone-neutral-variant-50");
css_variable!(NeutralVariant60, Color, public = "tone-neutral-variant-60");
css_variable!(NeutralVariant70, Color, public = "tone-neutral-variant-70");
css_variable!(NeutralVariant80, Color, public = "tone-neutral-variant-80");
css_variable!(NeutralVariant90, Color, public = "tone-neutral-variant-90");
css_variable!(NeutralVariant95, Color, public = "tone-neutral-variant-95");
css_variable!(NeutralVariant99, Color, public = "tone-neutral-variant-99");
css_variable!(NeutralVariant100, Color, public = "tone-neutral-variant-100");

// ── Error ─────────────────────────────────────────────────────────────────────

css_variable!(Error0, Color, public = "tone-error-0");
css_variable!(Error10, Color, public = "tone-error-10");
css_variable!(Error20, Color, public = "tone-error-20");
css_variable!(Error30, Color, public = "tone-error-30");
css_variable!(Error40, Color, public = "tone-error-40");
css_variable!(Error50, Color, public = "tone-error-50");
css_variable!(Error60, Color, public = "tone-error-60");
css_variable!(Error70, Color, public = "tone-error-70");
css_variable!(Error80, Color, public = "tone-error-80");
css_variable!(Error90, Color, public = "tone-error-90");
css_variable!(Error95, Color, public = "tone-error-95");
css_variable!(Error99, Color, public = "tone-error-99");
css_variable!(Error100, Color, public = "tone-error-100");
