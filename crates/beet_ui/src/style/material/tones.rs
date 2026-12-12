//! The tone tokens Rust names: each a palette's color at one of the tones a
//! sheet always declares, declared on `:root` by the cascade from the scope's
//! [`ThemeTones`].
//!
//! Every tone 0 to 100 of each palette is a token ([`ThemeTones::token`]),
//! named by its palette then its tone (`Primary24`) and keyed as these are,
//! `org.beet.ui#primary24`, so a const here is the key `$token:Primary40`
//! parses to. Each tone's css variable is its [`ThemeTones`] field's
//! address ([`ThemeTones::variable`]), ie
//! `--org-beet-ui-themeTones-neutral_light-94`, which no
//! [`FormatVariables`](crate::style::FormatVariables) touches in any build: a
//! script or a drawn file written against one build reads the same on every
//! other.
#![cfg_attr(rustfmt, rustfmt_skip)]
use crate::prelude::*;
use beet_core::prelude::*;

// ── Primary ───────────────────────────────────────────────────────────────────

token!(Primary0, Color);
token!(Primary10, Color);
token!(Primary20, Color);
token!(Primary30, Color);
token!(Primary40, Color);
token!(Primary50, Color);
token!(Primary60, Color);
token!(Primary70, Color);
token!(Primary80, Color);
token!(Primary90, Color);
token!(Primary95, Color);
token!(Primary99, Color);
token!(Primary100, Color);

// ── Secondary ─────────────────────────────────────────────────────────────────

token!(Secondary0, Color);
token!(Secondary10, Color);
token!(Secondary20, Color);
token!(Secondary30, Color);
token!(Secondary40, Color);
token!(Secondary50, Color);
token!(Secondary60, Color);
token!(Secondary70, Color);
token!(Secondary80, Color);
token!(Secondary90, Color);
token!(Secondary95, Color);
token!(Secondary99, Color);
token!(Secondary100, Color);

// ── Tertiary ──────────────────────────────────────────────────────────────────

token!(Tertiary0, Color);
token!(Tertiary10, Color);
token!(Tertiary20, Color);
token!(Tertiary30, Color);
token!(Tertiary40, Color);
token!(Tertiary50, Color);
token!(Tertiary60, Color);
token!(Tertiary70, Color);
token!(Tertiary80, Color);
token!(Tertiary90, Color);
token!(Tertiary95, Color);
token!(Tertiary99, Color);
token!(Tertiary100, Color);

// ── Neutral, light ───────────────────────────────────────────────────────────

token!(NeutralLight0, Color);
token!(NeutralLight8, Color);
token!(NeutralLight10, Color);
token!(NeutralLight20, Color);
token!(NeutralLight30, Color);
token!(NeutralLight40, Color);
token!(NeutralLight50, Color);
token!(NeutralLight60, Color);
token!(NeutralLight70, Color);
token!(NeutralLight80, Color);
token!(NeutralLight90, Color);
token!(NeutralLight94, Color);
token!(NeutralLight95, Color);
token!(NeutralLight99, Color);
token!(NeutralLight100, Color);

// ── Neutral, dark ────────────────────────────────────────────────────────────

token!(NeutralDark0, Color);
token!(NeutralDark8, Color);
token!(NeutralDark10, Color);
token!(NeutralDark20, Color);
token!(NeutralDark30, Color);
token!(NeutralDark40, Color);
token!(NeutralDark50, Color);
token!(NeutralDark60, Color);
token!(NeutralDark70, Color);
token!(NeutralDark80, Color);
token!(NeutralDark90, Color);
token!(NeutralDark94, Color);
token!(NeutralDark95, Color);
token!(NeutralDark99, Color);
token!(NeutralDark100, Color);

// ── NeutralVariant ────────────────────────────────────────────────────────────

token!(NeutralVariant0, Color);
token!(NeutralVariant10, Color);
token!(NeutralVariant20, Color);
token!(NeutralVariant30, Color);
token!(NeutralVariant40, Color);
token!(NeutralVariant50, Color);
token!(NeutralVariant60, Color);
token!(NeutralVariant70, Color);
token!(NeutralVariant80, Color);
token!(NeutralVariant90, Color);
token!(NeutralVariant95, Color);
token!(NeutralVariant99, Color);
token!(NeutralVariant100, Color);

// ── Error ─────────────────────────────────────────────────────────────────────

token!(Error0, Color);
token!(Error10, Color);
token!(Error20, Color);
token!(Error30, Color);
token!(Error40, Color);
token!(Error50, Color);
token!(Error60, Color);
token!(Error70, Color);
token!(Error80, Color);
token!(Error90, Color);
token!(Error95, Color);
token!(Error99, Color);
token!(Error100, Color);
