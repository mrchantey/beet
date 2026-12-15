//! The marks of a record's state, and their Material Design 3 rules: a
//! failed record ([`RecordFailure::classes`]) and one a draft holds unsaved
//! ([`UnsavedRecord::CLASS`]).
//!
//! The web underlines what an element shows of the record, the terminal
//! leads it with the state in brackets instead (`[invalid]`, `[unsaved]`),
//! so these rules are the screen's alone. A page may restyle either class in
//! its own words.
#![cfg_attr(rustfmt, rustfmt_skip)]
use crate::prelude::*;
use crate::style::*;
use crate::style::material::*;
use beet_core::prelude::*;

/// A failed record's elements, underlined wavy in the error color.
pub fn record_failed() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Screen)
		.with_selector(Selector::class(RecordFailure::FAILED))
		.with_canonical(DecorationLine::underline())
		.with_value(style::properties::DecorationStyleProp, DecorationStyle::Wavy)
		.with_token(style::properties::DecorationColor, colors::Error).unwrap()
}

/// An unsaved record's elements, underlined dashed in the tertiary color.
pub fn record_unsaved() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Screen)
		.with_selector(Selector::class(UnsavedRecord::CLASS))
		.with_canonical(DecorationLine::underline())
		.with_value(style::properties::DecorationStyleProp, DecorationStyle::Dash)
		.with_token(style::properties::DecorationColor, colors::Tertiary).unwrap()
}
