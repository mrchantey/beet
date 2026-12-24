//! How a chart looks: its classes and the default rules.
use crate::prelude::*;
use beet_ui::prelude::style::*;
use beet_ui::style::material::colors;
use beet_ui::style::properties;

/// The class of a [`Chart`]'s figure.
pub const CHART: ClassName = ClassName::new_static("chart");
/// The mark of one figure, a point or a bar.
pub const CHART_MARK: ClassName = ClassName::new_static("chart-mark");
/// A mark that is a point rather than a bar, ringed in the page's color.
pub const CHART_POINT: ClassName = ClassName::new_static("chart-point");
/// The mark of an estimated figure, drawn hollow.
pub const CHART_HOLLOW: ClassName = ClassName::new_static("chart-hollow");
/// A mark too close to the next to be drawn, still there to be read.
pub const CHART_QUIET: ClassName = ClassName::new_static("chart-quiet");
/// The line through a series' figures.
pub const CHART_LINE: ClassName = ClassName::new_static("chart-line");
/// A line across a chart at a round number.
pub const CHART_GRID: ClassName = ClassName::new_static("chart-grid");
/// The line a chart's figures stand on.
pub const CHART_AXIS: ClassName = ClassName::new_static("chart-axis");
/// A period or category a panel has no figure in.
pub const CHART_GAP: ClassName = ClassName::new_static("chart-gap");
/// A shape in a chart's legend that is no series'.
pub const CHART_KEY: ClassName = ClassName::new_static("chart-key");
/// Words beside a chart: its axes, its legend, its figures.
pub const CHART_LABEL: ClassName = ClassName::new_static("chart-label");
/// Words of a chart that end where they are placed.
pub const CHART_LABEL_END: ClassName = ClassName::new_static("chart-label-end");
/// Words of a chart centered where they are placed.
pub const CHART_LABEL_MIDDLE: ClassName =
	ClassName::new_static("chart-label-middle");
/// A panel's name.
pub const CHART_HEADING: ClassName = ClassName::new_static("chart-heading");
/// A chart's title.
pub const CHART_TITLE: ClassName = ClassName::new_static("chart-title");
/// What a chart's figures rest on, in words beneath it.
pub const CHART_NOTES: ClassName = ClassName::new_static("chart-notes");
/// The table of a chart whose figures are entities.
pub const CHART_TABLE: ClassName = ClassName::new_static("chart-table");

/// The default look of every chart, and the names its parts are styled by.
/// Its series wear the design tokens that tell kinds apart, `$token:Category1`
/// and on.
pub struct ChartStyle;

impl ChartStyle {
	/// The class filling a shape with the color of series `color`, from 0.
	pub fn fill_class(color: usize) -> ClassName {
		format!("chart-fill-{}", color + 1).into()
	}

	/// The class drawing a shape's outline in the color of series `color`,
	/// from 0.
	pub fn stroke_class(color: usize) -> ClassName {
		format!("chart-stroke-{}", color + 1).into()
	}

	fn tokens() -> [Token; ChartData::COLORS] {
		[
			colors::Category1.into(),
			colors::Category2.into(),
			colors::Category3.into(),
			colors::Category4.into(),
			colors::Category5.into(),
			colors::Category6.into(),
			colors::Category7.into(),
			colors::Category8.into(),
		]
	}

	/// Declares its rules on `app`.
	pub(crate) fn install(app: &mut App) {
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(Self::rules());
	}

	fn rules() -> Vec<Rule> {
		let tone = |token: Token| Paint::Token(token);
		let rule = |class: ClassName| {
			Rule::new().with_selector(Selector::class(class))
		};
		let view = || {
			Rule::new().with_selector(Selector::child(
				Selector::class(CHART),
				Selector::tag("svg"),
			))
		};
		let mut rules = vec![
			rule(CHART)
				.with_canonical(Display::Block)
				.with_value(properties::MarginProp, Spacing {
					bottom: Length::Rem(1.),
					..Spacing::DEFAULT
				})
				.with_value(properties::MaxWidth, Length::Percent(100.))
				.with_value(properties::OverflowXProp, Overflow::Auto),
			view()
				.with_canonical(Display::Block)
				.with_value(properties::Width, Length::Percent(100.))
				.with_value(properties::MaxWidth, Length::Px(800.)),
			// past a narrow page's width it scrolls, rather than shrinking its
			// words out of reading, where a terminal draws it to fit
			view()
				.with_media(MediaQuery::Screen)
				.with_value(properties::MinWidth, Length::Px(560.)),
			// a point is apart from the line or the bar it is on
			rule(CHART_POINT)
				.with_value(
					properties::StrokeProp,
					tone(colors::Surface.into()),
				)
				.with_value(properties::StrokeWidthProp, 2.0_f32),
			rule(CHART_HOLLOW)
				.with_value(properties::FillProp, tone(colors::Surface.into()))
				.with_value(properties::StrokeWidthProp, 2.0_f32),
			rule(CHART_NOTES)
				.with_token(
					properties::ForegroundColor,
					colors::OnSurfaceVariant,
				)
				.unwrap()
				.with_value(properties::FontSize, Length::Rem(0.875)),
			rule(CHART_TABLE).with_value(properties::MarginProp, Spacing {
				top: Length::Rem(0.5),
				..Spacing::DEFAULT
			}),
			rule(CHART_QUIET).with_value(properties::OpacityProp, 0.0_f32),
			rule(CHART_LINE)
				.with_value(properties::FillProp, Paint::None)
				.with_value(properties::StrokeWidthProp, 2.0_f32)
				.with_value(properties::StrokeJoinProp, StrokeJoin::Round)
				.with_value(properties::StrokeCapProp, StrokeCap::Round),
			rule(CHART_GRID)
				.with_value(
					properties::StrokeProp,
					tone(colors::OutlineVariant.into()),
				)
				.with_value(properties::StrokeWidthProp, 1.0_f32),
			rule(CHART_AXIS)
				.with_value(
					properties::StrokeProp,
					tone(colors::Outline.into()),
				)
				.with_value(properties::StrokeWidthProp, 1.0_f32),
			rule(CHART_GAP).with_value(
				properties::FillProp,
				tone(colors::SurfaceContainerHigh.into()),
			),
			rule(CHART_KEY)
				.with_value(
					properties::FillProp,
					tone(colors::OnSurfaceVariant.into()),
				)
				.with_value(
					properties::StrokeProp,
					tone(colors::OnSurfaceVariant.into()),
				)
				.with_value(properties::StrokeWidthProp, 1.5_f32),
			rule(CHART_LABEL)
				.with_value(
					properties::FillProp,
					tone(colors::OnSurfaceVariant.into()),
				)
				.with_value(properties::FontSize, Length::Px(12.)),
			rule(CHART_LABEL_END)
				.with_value(properties::TextAnchorProp, TextAlign::Right),
			rule(CHART_LABEL_MIDDLE)
				.with_value(properties::TextAnchorProp, TextAlign::Center),
			rule(CHART_HEADING)
				.with_value(
					properties::FillProp,
					tone(colors::OnSurface.into()),
				)
				.with_value(properties::FontSize, Length::Px(13.)),
			rule(CHART_TITLE)
				.with_value(
					properties::FillProp,
					tone(colors::OnSurface.into()),
				)
				.with_value(properties::FontSize, Length::Px(18.)),
		];
		for (index, token) in Self::tokens().into_iter().enumerate() {
			rules.push(
				rule(Self::fill_class(index))
					.with_value(properties::FillProp, tone(token.clone())),
			);
			rules.push(
				rule(Self::stroke_class(index))
					.with_value(properties::StrokeProp, tone(token)),
			);
		}
		// a key drawn hollow has no fill, whichever rule is written last
		rules.push(
			Rule::new()
				.with_selector(Selector::AllOf(vec![
					Selector::class(CHART_KEY),
					Selector::class(CHART_HOLLOW),
				]))
				.with_value(properties::FillProp, tone(colors::Surface.into())),
		);
		rules
	}
}
