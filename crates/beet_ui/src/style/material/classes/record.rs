//! The marks of a record's state, and their Material Design 3 rules: a
//! failed record ([`RecordFailure::classes`]) or one whose url does not read
//! ([`RecordParamsFault::classes`]), one a draft holds unsaved
//! ([`UnsavedRecord::CLASS`]), one its url no longer says
//! ([`RecordParamsStale::classes`]), and a listed row's, the file a user's
//! patch lies over ([`RowMark::Changed`]) and the row its list has open
//! ([`OpenedRow::CLASS`]). The other row marks it declares and leaves alone
//! ([`row_marks`]), a page's to style.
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
use beet_net::prelude::RecordParamsFault;
use beet_net::prelude::RecordParamsStale;

/// What a record or an account is labeled by its group's moderators
/// ([`ModerationLabels`](crate::prelude::ModerationLabels)).
pub const RECORD_LABEL: ClassName = ClassName::new_static("record-label");

/// A moderator's label, the error color's text.
pub fn record_label() -> Rule {
	Rule::new()
		.with_selector(Selector::class(RECORD_LABEL))
		.with_token(style::properties::ForegroundColor, colors::Error).unwrap()
		.with_token(style::properties::FontWeightProp, typography::WeightMedium).unwrap()
}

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

/// The elements of a record whose url does not read, underlined wavy in the
/// error color as a failed record's are.
pub fn record_params_failed() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Screen)
		.with_selector(Selector::class(RecordParamsFault::FAILED))
		.with_canonical(DecorationLine::underline())
		.with_value(style::properties::DecorationStyleProp, DecorationStyle::Wavy)
		.with_token(style::properties::DecorationColor, colors::Error).unwrap()
}

/// The elements of a record its url no longer says, underlined in the
/// error color, doubled: what the address bar holds is not what they
/// show.
pub fn record_params_stale() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Screen)
		.with_selector(Selector::class(RecordParamsStale::STALE))
		.with_canonical(DecorationLine::underline())
		.with_value(style::properties::DecorationStyleProp, DecorationStyle::Double)
		.with_token(style::properties::DecorationColor, colors::Error).unwrap()
}

/// A listed file the user's patch lies over, underlined in the
/// secondary color: what it shows is theirs, over what its package holds.
pub fn record_changed() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Screen)
		.with_selector(Selector::class(RowMark::Changed.class()))
		.with_canonical(DecorationLine::underline())
		.with_value(style::properties::DecorationStyleProp, DecorationStyle::Solid)
		.with_token(style::properties::DecorationColor, colors::Secondary).unwrap()
}

/// The row its list has open, filled with the secondary container.
pub fn record_open() -> Rule {
	Rule::new()
		.with_selector(Selector::class(OpenedRow::CLASS))
		.with_token(style::properties::BackgroundColor, colors::SecondaryContainer).unwrap()
}

/// The row marks a page alone styles, a `published` file, a `created`
/// record and a file its author may commit ([`CommittableRow::CLASS`]),
/// declared with nothing set, so each is a known class wherever a list
/// renders, and a page reaches what sits in a row by `within`.
pub fn row_marks() -> Rule {
	Rule::new().with_selector(Selector::AnyOf(vec![
		Selector::class(RowMark::Published.class()),
		Selector::class(RowMark::Created.class()),
		Selector::class(CommittableRow::CLASS),
	]))
}
