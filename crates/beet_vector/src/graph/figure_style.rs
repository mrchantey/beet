//! The classes a figure draws with and the rules that style them.
use crate::prelude::*;
use beet_ui::style::DashArray;
use beet_ui::style::DecorationLine;
use beet_ui::style::Display;
use beet_ui::style::FontWeight;
use beet_ui::style::Length;
use beet_ui::style::Overflow;
use beet_ui::style::Paint;
use beet_ui::style::Spacing;
use beet_ui::style::StrokeCap;
use beet_ui::style::StrokeJoin;
use beet_ui::style::TextAlign;
use beet_ui::style::material::colors;
use beet_ui::style::properties;

/// The classes of what a [`NetworkView`], a [`StockFlowView`], a
/// [`CausalLoopView`] and an [`InfluenceView`] draw, for a document's own
/// rules. A network's link also carries `kind-<kind>` and `certainty-<certainty>`, each a
/// slug of its word.
pub mod network_classes {
	use beet_core::prelude::ClassName;

	/// The figure a network is drawn in.
	pub const NETWORK: ClassName = ClassName::new_static("network");
	/// The picture itself.
	pub const PICTURE: ClassName = ClassName::new_static("network-picture");
	/// A node's box.
	pub const NODE: ClassName = ClassName::new_static("network-node");
	/// A closed group's box.
	pub const GROUP: ClassName = ClassName::new_static("network-group");
	/// The area around an open group's nodes.
	pub const CLUSTER: ClassName = ClassName::new_static("network-cluster");
	/// The words in a box.
	pub const TEXT: ClassName = ClassName::new_static("network-text");
	/// A smaller word: a group's count, a cluster's name, the legend's.
	pub const NOTE: ClassName = ClassName::new_static("network-note");
	/// A link's line.
	pub const LINK: ClassName = ClassName::new_static("network-link");
	/// A link's arrowhead.
	pub const ARROW: ClassName = ClassName::new_static("network-arrow");
	/// An arrowhead drawn by its strokes alone.
	pub const ARROW_OPEN: ClassName =
		ClassName::new_static("network-arrow-open");
	/// The word on a link.
	pub const WORD: ClassName = ClassName::new_static("network-word");
	/// What is selected, and what is linked to it.
	pub const SELECTED: ClassName = ClassName::new_static("network-selected");
	/// What is not linked to the selection.
	pub const FADED: ClassName = ClassName::new_static("network-faded");
	/// The node imagined gone, and its links.
	pub const GONE: ClassName = ClassName::new_static("network-gone");
	/// A node cut off with it gone.
	pub const CUT_OFF: ClassName = ClassName::new_static("network-cut-off");
	/// The sentence saying a picture is a what-if.
	pub const WHAT_IF: ClassName = ClassName::new_static("network-what-if");
	/// The detail of what is selected.
	pub const DETAIL: ClassName = ClassName::new_static("network-detail");
	/// The list saying what the picture shows.
	pub const LIST: ClassName = ClassName::new_static("network-list");
	/// The outside of a pipe something flows along.
	pub const PIPE: ClassName = ClassName::new_static("network-pipe");
	/// The inside of it.
	pub const PIPE_INSIDE: ClassName =
		ClassName::new_static("network-pipe-inside");
	/// A flow's valve.
	pub const VALVE: ClassName = ClassName::new_static("network-valve");
	/// The cloud a flow across the boundary comes from or goes to.
	pub const CLOUD: ClassName = ClassName::new_static("network-cloud");
	/// A stock whose reported close is not what its flows come to.
	pub const UNEXPLAINED: ClassName =
		ClassName::new_static("network-unexplained");
	/// A stock whose close nobody can work out.
	pub const INCOMPLETE: ClassName =
		ClassName::new_static("network-incomplete");
	/// The two strokes across a link that acts late.
	pub const DELAY: ClassName = ClassName::new_static("network-delay");
	/// The mark saying which way a link moves what it leads to.
	pub const SIGN: ClassName = ClassName::new_static("network-sign");
	/// The name of a loop, ie `R1`.
	pub const LOOP: ClassName = ClassName::new_static("network-loop");
	/// Where pictures sit side by side.
	pub const PANELS: ClassName = ClassName::new_static("network-panels");
	/// Someone holding a power.
	pub const POWER: ClassName = ClassName::new_static("network-power");
	/// The heading of a column.
	pub const HEADING: ClassName = ClassName::new_static("network-heading");
}

/// The colors kinds take in turn, each beside an arrowhead's shape and a
/// word, so none is told by color alone.
const TONES: usize = 4;

/// How each certainty is drawn, the surest first: the lengths of its dashes
/// and the gaps between them.
const DASHES: [&[f32]; 5] =
	[&[], &[9., 5.], &[2., 5.], &[12., 4., 2., 4.], &[5., 9.]];

/// The dashes of a link whose certainty is unknown, the sparsest.
const UNKNOWN_DASH: &[f32] = &[1., 8.];

/// The class coloring the kind numbered `kind`.
pub(super) fn tone_class(kind: usize) -> ClassName {
	ClassName::string(format!("network-tone-{}", kind % TONES))
}

/// The class drawing the certainty numbered `certainty`, `None` for one
/// unknown.
pub(super) fn dash_class(certainty: Option<usize>) -> ClassName {
	match certainty {
		Some(index) => ClassName::string(format!(
			"network-dash-{}",
			index.min(DASHES.len() - 1)
		)),
		None => ClassName::new_static("network-dash-unknown"),
	}
}

/// The rules styling a [`NetworkView`]'s figure, picture and list.
pub(super) fn figure_rules() -> Vec<Rule> {
	use network_classes::*;
	let paint = |color: Token| Paint::Token(color);
	let rule =
		|class: ClassName| Rule::new().with_selector(Selector::class(class));
	let spacing = |top: f32, bottom: f32| Spacing {
		top: Length::Rem(top),
		bottom: Length::Rem(bottom),
		..Spacing::DEFAULT
	};
	let tones: [(Token, usize); TONES] = [
		(colors::Primary.into(), 0),
		(colors::Tertiary.into(), 1),
		(colors::OnSurfaceVariant.into(), 2),
		(colors::Secondary.into(), 3),
	];
	let mut rules = vec![
		rule(NETWORK)
			.with_canonical(Display::Block)
			.with_value(properties::MarginProp, spacing(0., 1.))
			.with_value(properties::MaxWidth, Length::Percent(100.))
			.with_value(properties::OverflowXProp, Overflow::Auto),
		// its own width, scrolled where the page is narrower, so its words
		// are never shrunk past reading; no `display` here, which would show
		// its words as prose in a terminal, where an `<svg>` is hidden
		rule(PICTURE).with_value(properties::MaxWidth, Length::Percent(1000.)),
		rule(NODE)
			.with_value(
				properties::FillProp,
				paint(colors::PrimaryContainer.into()),
			)
			.with_value(properties::StrokeProp, paint(colors::Outline.into()))
			.with_value(properties::StrokeWidthProp, 1_f32),
		rule(GROUP)
			.with_value(
				properties::FillProp,
				paint(colors::SecondaryContainer.into()),
			)
			.with_value(properties::StrokeProp, paint(colors::Outline.into()))
			.with_value(properties::StrokeWidthProp, 1.5_f32),
		rule(CLUSTER)
			.with_value(
				properties::FillProp,
				paint(colors::SurfaceContainer.into()),
			)
			.with_value(
				properties::StrokeProp,
				paint(colors::OutlineVariant.into()),
			)
			.with_value(properties::StrokeWidthProp, 1_f32),
		rule(TEXT)
			.with_value(properties::FillProp, paint(colors::OnSurface.into()))
			.with_value(properties::TextAnchorProp, TextAlign::Center)
			.with_value(properties::FontSize, Length::Px(13.)),
		rule(NOTE)
			.with_value(
				properties::FillProp,
				paint(colors::OnSurfaceVariant.into()),
			)
			.with_value(properties::FontSize, Length::Px(11.)),
		rule(LINK)
			.with_value(properties::FillProp, Paint::None)
			.with_value(properties::StrokeWidthProp, 1.75_f32)
			.with_value(properties::StrokeCapProp, StrokeCap::Round),
		rule(ARROW)
			.with_value(properties::StrokeWidthProp, 1_f32)
			.with_value(properties::StrokeJoinProp, StrokeJoin::Round),
		rule(WORD)
			.with_value(properties::FillProp, paint(colors::OnSurface.into()))
			.with_value(properties::TextAnchorProp, TextAlign::Center)
			.with_value(properties::FontSize, Length::Px(11.))
			// the page behind the line it is written over
			.with_value(properties::StrokeProp, paint(colors::Surface.into()))
			.with_value(properties::StrokeWidthProp, 4_f32)
			.with_value(properties::StrokeJoinProp, StrokeJoin::Round),
	];
	for (color, tone) in tones {
		rules.push(
			rule(tone_class(tone))
				.with_value(properties::StrokeProp, paint(color.clone())),
		);
		rules.push(
			Rule::new()
				.with_selector(Selector::AllOf(vec![
					Selector::class(ARROW),
					Selector::class(tone_class(tone)),
				]))
				.with_value(properties::FillProp, paint(color)),
		);
	}
	for (index, dashes) in DASHES.into_iter().enumerate() {
		rules.push(rule(dash_class(Some(index))).with_value(
			properties::StrokeDashProp,
			DashArray(dashes.to_vec()),
		));
	}
	rules.extend([
		rule(dash_class(None)).with_value(
			properties::StrokeDashProp,
			DashArray(UNKNOWN_DASH.to_vec()),
		),
		// by its strokes, and wider so it is as heavy as a filled one
		Rule::new()
			.with_selector(Selector::AllOf(vec![
				Selector::class(ARROW),
				Selector::class(ARROW_OPEN),
				Selector::class(ARROW_OPEN),
			]))
			.with_value(properties::FillProp, Paint::None)
			.with_value(properties::StrokeWidthProp, 1.75_f32),
		rule(PIPE)
			.with_value(properties::StrokeProp, paint(colors::Primary.into()))
			.with_value(properties::StrokeWidthProp, 7_f32),
		rule(PIPE_INSIDE)
			.with_value(
				properties::StrokeProp,
				paint(colors::PrimaryContainer.into()),
			)
			.with_value(properties::StrokeWidthProp, 3.5_f32),
		rule(VALVE)
			.with_value(properties::FillProp, paint(colors::Primary.into()))
			.with_value(properties::StrokeProp, paint(colors::Surface.into()))
			.with_value(properties::StrokeWidthProp, 1_f32),
		rule(CLOUD)
			.with_value(
				properties::FillProp,
				paint(colors::SurfaceContainer.into()),
			)
			.with_value(properties::StrokeProp, paint(colors::Outline.into()))
			.with_value(properties::StrokeWidthProp, 1.25_f32),
		rule(UNEXPLAINED)
			.with_value(
				properties::FillProp,
				paint(colors::ErrorContainer.into()),
			)
			.with_value(properties::StrokeProp, paint(colors::Error.into()))
			.with_value(properties::StrokeWidthProp, 2_f32),
		rule(INCOMPLETE).with_value(
			properties::StrokeDashProp,
			DashArray(UNKNOWN_DASH.iter().map(|dash| dash * 0.6).collect()),
		),
		rule(DELAY)
			.with_value(properties::FillProp, Paint::None)
			.with_value(properties::StrokeWidthProp, 2_f32),
		rule(SIGN)
			.with_canonical(FontWeight::Bold)
			.with_value(properties::FontSize, Length::Px(16.)),
		rule(LOOP)
			.with_canonical(FontWeight::Bold)
			.with_value(properties::FontSize, Length::Px(15.)),
		rule(PANELS)
			.with_value(properties::DisplayProp, Display::Flex)
			.with_value(properties::FlexWrapProp, style::FlexWrap::Wrap)
			.with_value(properties::ColumnGapProp, Length::Rem(2.))
			.with_value(properties::RowGapProp, Length::Rem(1.)),
		rule(POWER).with_value(properties::StrokeWidthProp, 2_f32),
		rule(HEADING)
			.with_canonical(FontWeight::Bold)
			.with_value(properties::FontSize, Length::Px(13.)),
		rule(FADED).with_value(properties::OpacityProp, 0.3_f32),
		rule(GONE)
			.with_value(properties::OpacityProp, 0.45_f32)
			.with_value(properties::StrokeDashProp, DashArray(vec![3., 4.])),
		Rule::new()
			.with_selector(Selector::AllOf(vec![
				Selector::class(GONE),
				Selector::class(NODE),
			]))
			.with_value(properties::FillProp, Paint::None),
		Rule::new()
			.with_selector(Selector::AllOf(vec![
				Selector::class(CUT_OFF),
				Selector::AnyOf(vec![
					Selector::class(NODE),
					Selector::class(GROUP),
				]),
			]))
			.with_value(
				properties::FillProp,
				paint(colors::ErrorContainer.into()),
			)
			.with_value(properties::StrokeProp, paint(colors::Error.into())),
		Rule::new()
			.with_selector(Selector::AllOf(vec![
				Selector::class(SELECTED),
				Selector::AnyOf(vec![
					Selector::class(NODE),
					Selector::class(GROUP),
					Selector::class(LINK),
				]),
			]))
			.with_value(properties::StrokeWidthProp, 3_f32),
		// said by weight as well as by the words, which name it a what-if
		rule(WHAT_IF)
			.with_canonical(FontWeight::Bold)
			.with_value(properties::MarginProp, spacing(0.5, 0.5)),
		rule(DETAIL).with_value(properties::MarginProp, spacing(0.5, 1.)),
		rule(LIST).with_value(properties::MarginProp, spacing(0.5, 0.)),
		// a box in the picture is a link by its shape, never underlined
		Rule::new()
			.with_selector(Selector::child(
				Selector::class(PICTURE),
				Selector::tag("a"),
			))
			.with_canonical(DecorationLine::DEFAULT),
	]);
	rules
}
