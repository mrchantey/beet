//! [`FactoryPlugin`]: the factory's widgets and their rules.
use crate::prelude::*;
use beet_ui::prelude::*;
use bevy::time::common_conditions::on_real_timer;

/// Registers the factory's widgets, the inbox's [`ReviewFeed`],
/// [`PlanNexts`] and [`Runners`] and a plan page's [`PlanGoals`], and the
/// rules laying out what they show, and the sessions its service holds
/// ([`RunnerSessions`]), the command starting one ([`StartPlan`]) and the
/// window onto them ([`SessionWindow`]), and a review's page answering it
/// ([`ReviewForm`]) through the route it posts to ([`AnswerReview`]).
#[derive(Debug, Default, Clone, Copy)]
pub struct FactoryPlugin;

/// A plan's Next section, its `Key: value` lines kept on lines of their own
/// as written, which markdown would join into one paragraph.
pub const PLAN_NEXT: ClassName = ClassName::new_static("plan-next");

/// A plan page's parent goal and child goals ([`PlanGoals`]).
pub const PLAN_GOALS: ClassName = ClassName::new_static("plan-goals");

/// A [`SessionWindow`]'s row, the list beside the session chosen.
pub const SESSIONS: ClassName = ClassName::new_static("sessions");

/// The list of sessions ([`SessionList`]).
pub const SESSION_LIST: ClassName = ClassName::new_static("session-list");

/// The session chosen, within a [`SessionWindow`]: its transcript scrolling
/// above its composer.
pub const SESSION_PANE: ClassName = ClassName::new_static("session-pane");

/// A review's decisions in a session's window ([`SessionDecisions`]).
pub const SESSION_DECISIONS: ClassName =
	ClassName::new_static("session-decisions");

/// A review's decisions on its page ([`ReviewForm`]).
pub const REVIEW_FORM: ClassName = ClassName::new_static("review-form");

/// One option of a decision, its button beside what it means.
pub const DECISION_OPTION: ClassName = ClassName::new_static("decision-option");

/// What awaits the operator and what merged ([`ReviewFeed`]).
pub const REVIEW_FEED: ClassName = ClassName::new_static("review-feed");

/// The board of every goal ([`GoalBoard`]).
pub const GOAL_BOARD: ClassName = ClassName::new_static("goal-board");

/// One state's column of the [`GoalBoard`].
pub const GOAL_COLUMN: ClassName = ClassName::new_static("goal-column");

impl Plugin for FactoryPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(
			ReviewFeed,
			PlanNexts,
			PlanGoals,
			GoalBoard,
			Runners,
			SessionWindow,
			ReviewForm,
		)>()
		.register_type::<Goal>()
		.register_type::<FeedSeen>()
		.register_type::<Night>()
		.register_type::<SeenFeed>()
		.register_type::<RunnerSessions>()
		.register_type::<RunnerSession>()
		.register_type::<SessionState>()
		.register_type::<LiveStates>()
		.register_type::<StartPlan>()
		.register_type::<SessionList>()
		.register_type::<SessionDecisions>()
		.register_type::<AnswerReview>()
		.add_message::<RequestFrameAt>()
		.add_observer(crate::decision::DecisionForm::on_submit)
		.add_systems(
			Update,
			(
				crate::runner_session::tend_sessions
					.run_if(Self::every(RunnerSessions::TEND)),
				RunnerSessions::keep_pace
					.run_if(any_with_component::<RunnerSessions>),
				(
					crate::session_list::refresh_session_lists,
					crate::decision::refresh_decisions,
				)
					.after(crate::runner_session::tend_sessions)
					.run_if(Self::every(RunnerSessions::TEND)),
				(
					crate::live_state::report_live_states,
					crate::live_state::fetch_live_states,
				)
					.after(crate::runner_session::tend_sessions)
					.run_if(Self::every(RunnerSessions::TEND)),
				crate::runner_session::refresh_factories
					.run_if(Self::every(Duration::from_secs(120))),
			),
		);
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules([
				// the columns side by side, scrolled across where they
				// outgrow the page
				Rule::new()
					.with_selector(Selector::class(GOAL_BOARD))
					.with_value(
						style::properties::DisplayProp,
						style::Display::Flex,
					)
					.with_value(
						style::properties::ColumnGapProp,
						style::Length::Rem(1.),
					)
					.with_value(
						style::properties::OverflowXProp,
						style::Overflow::Auto,
					),
				Rule::new()
					.with_selector(Selector::class(GOAL_COLUMN))
					.with_value(
						style::properties::MinWidth,
						style::Length::Rem(14.),
					),
				Rule::new()
					.with_selector(Selector::descendant(
						Selector::class(PLAN_NEXT),
						Selector::tag("p"),
					))
					.with_canonical(style::WhiteSpace::PreWrap),
				// set apart from the page's title beneath it
				Rule::new()
					.with_selector(Selector::class(PLAN_GOALS))
					.with_value(
						style::properties::MarginProp,
						style::Spacing {
							bottom: style::Length::Rem(1.),
							..style::Spacing::DEFAULT
						},
					),
				// the row fills its host, whose transcript scrolls within it
				Rule::new()
					.with_selector(Selector::class(SESSIONS))
					.with_value(
						style::properties::DisplayProp,
						style::Display::Flex,
					)
					.with_value(
						style::properties::AlignItemsProp,
						style::AlignItems::Stretch,
					)
					.with_value(style::properties::FlexGrowProp, 1_f32)
					.with_value(
						style::properties::MinHeight,
						style::Length::Px(0.),
					),
				Rule::new()
					.with_selector(Selector::class(SESSION_LIST))
					.with_value(
						style::properties::Width,
						style::Length::Rem(18.),
					)
					.with_value(style::properties::FlexShrinkProp, 0_f32)
					.with_value(
						style::properties::OverflowYProp,
						style::Overflow::Auto,
					),
				Rule::new()
					.with_selector(Selector::class(SESSION_PANE))
					.with_value(
						style::properties::DisplayProp,
						style::Display::Flex,
					)
					.with_value(
						style::properties::FlexDirectionProp,
						style::Direction::Vertical,
					)
					.with_value(
						style::properties::AlignItemsProp,
						style::AlignItems::Stretch,
					)
					.with_value(style::properties::FlexGrowProp, 1_f32)
					.with_value(
						style::properties::MinWidth,
						style::Length::Px(0.),
					)
					.with_value(
						style::properties::MinHeight,
						style::Length::Px(0.),
					),
				// at most half the window, the conversation the rest
				Rule::new()
					.with_selector(Selector::class(SESSION_DECISIONS))
					.with_value(
						style::properties::MaxHeight,
						style::Length::ViewportHeight(50.),
					)
					.with_value(style::properties::FlexShrinkProp, 0_f32)
					.with_value(
						style::properties::OverflowYProp,
						style::Overflow::Auto,
					),
				Rule::new()
					.with_selector(Selector::class(DECISION_OPTION))
					.with_value(
						style::properties::DisplayProp,
						style::Display::Flex,
					)
					.with_value(
						style::properties::ColumnGapProp,
						style::Length::Rem(1.),
					),
			]);
	}
}

impl FactoryPlugin {
	/// Run condition: `interval` has passed by the wall clock, a resting
	/// server's virtual one moving a fraction of a second an update. Never in
	/// a world built from its plugins alone, which has no such clock.
	fn every(interval: Duration) -> impl SystemCondition<()> {
		resource_exists::<Time<Real>>.and_then(on_real_timer(interval))
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;

	/// A factory of two started plans, one under the word before `started`,
	/// each with a review awaiting a reply, one in the word before
	/// `summary`, and a child goal approved.
	const FACTORY: &[(&str, &str)] = &[
		(
			"main.bsx",
			r#"<Router {Layout(Document("templates/Layout.bsx"))}>
	<RoutesFolder src="." filter=GlobFilter{exclude:["templates/**"]} gathered="**/reviews/*"/>
</Router>"#,
		),
		(
			"templates/Layout.bsx",
			"<html><body><PlanGoals/><main><slot/></main></body></html>",
		),
		("index.bsx", "<h1>Inbox</h1><ReviewFeed/><PlanNexts/>"),
		("board.bsx", "<GoalBoard/>"),
		(
			"plans/running/factory/index.md",
			"+++\n[Goal]\nmerged = { \"2\" = 2026-12-21T21:23:21Z }\n+++\n\n# Factory\n\n## Next\n\nPhase: 3\n",
		),
		("plans/running/factory/reviews/3-old/1-stop.md", "the stop"),
		(
			"plans/started/chat/index.md",
			"+++\n[Goal]\nparent = \"factory\"\nphase = \"2\"\nverb = \"build\"\nrunner = \"r6\"\nmachine = \"cat\"\nwaits = [\"factory 2\"]\n+++\n\n# Chat\n\n## Next\n\nPhase: 2\n",
		),
		(
			"plans/started/chat/reviews/2-words/1-summary.md",
			"the summary",
		),
		(
			"plans/approved/review/index.md",
			"+++\n[Goal]\nparent = \"factory\"\nwaits = [\"factory 9\"]\n+++\n\n# Review\n\n## Next\n\nPhase: 1\n",
		),
	];

	/// `files` loaded as a launch loads them, each page's html by its path.
	async fn serve(files: &[(&str, &str)]) -> impl AsyncFnMut(&str) -> String {
		let store = BlobStore::temp();
		for (path, text) in files {
			store
				.insert(&FwdPath::new(*path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let mut world = (AsyncPlugin, RouterPlugin, FactoryPlugin).into_world();
		let root = entry_build::load_entry_owned(
			&mut world,
			ResolvedEntry::source(store, fwd_path!("main.bsx")),
		)
		.await
		.unwrap();
		async move |path: &str| {
			world
				.entity_mut(root)
				.exchange(Request::get(path).with_accept(MediaType::Html))
				.await
				.unwrap_str()
				.await
		}
	}

	/// REGRESSION: this crate declares no cargo feature, and the empty list
	/// of them had no type to infer.
	#[beet_core::test]
	fn a_crate_of_no_features_registers() {
		crate_registration!()
			.crate_name()
			.xpect_eq(env!("CARGO_PKG_NAME"));
	}

	/// The inbox holds every started plan's Next, and no other's.
	#[beet_core::test]
	async fn the_inbox_lists_what_is_in_hand() {
		serve(FACTORY).await("/")
			.await
			.xpect_contains("Phase: 2")
			.xpect_contains("Phase: 3")
			.xnot()
			.xpect_contains("Phase: 1");
	}

	/// A plan's page links its parent goal and lists its child goals, and
	/// any other page shows neither.
	#[beet_core::test]
	async fn a_plan_links_its_goals() {
		let mut get = serve(FACTORY).await;
		get("/plans/running/factory")
			.await
			.xpect_contains("Child goals")
			.xpect_contains(r#"href="/plans/started/chat""#)
			.xpect_contains(r#"href="/plans/approved/review""#)
			.xnot()
			.xpect_contains("Parent goal");
		get("/plans/started/chat")
			.await
			.xpect_contains("Parent goal")
			.xpect_contains(r#"href="/plans/running/factory""#);
		get("/").await.xnot().xpect_contains("Parent goal");
	}

	/// The board holds every goal under its state, a child beneath a parent
	/// sharing its state and naming one that does not.
	#[beet_core::test]
	async fn the_board_lists_every_goal() {
		let page = serve(FACTORY).await("/board").await;
		page.as_str()
			.xpect_contains("started (2)")
			.xpect_contains("approved (1)")
			.xpect_contains("completed (0)")
			.xpect_contains("phase 2 (build)")
			.xpect_contains("r6 on cat")
			.xpect_contains("waits on factory 9")
			// the one goal whose waits are met is in hand
			.xnot()
			.xpect_contains("ready");
		// the approved child alone names its parent, the started one beneath it
		page.matches("part of factory").count().xpect_eq(1);
	}

	/// A goal that does not read is named with why, every other page of the
	/// factory standing.
	#[beet_core::test]
	async fn a_goal_unread_takes_down_no_page() {
		let mut files = FACTORY.to_vec();
		files.push((
			"plans/started/astray/index.md",
			"+++\n[Goal]\nmerged = [\"1\"]\n+++\n\n# Astray\n",
		));
		let mut get = serve(&files).await;
		get("/board")
			.await
			.xpect_contains("started (3)")
			.xpect_contains("goal not read")
			.xpect_contains("r6 on cat");
		get("/")
			.await
			.xpect_contains("astray, goal not read")
			.xpect_contains("Phase: 2");
		get("/plans/running/factory")
			.await
			.xpect_contains("Child goals");
	}

	/// A parent the factory does not hold is named with no link, and goals
	/// each the other's parent are both on the board. An approved plan says
	/// whether its waits are met, unsaid or its goal not read.
	#[beet_core::test]
	async fn shows_a_goal_whose_parent_is_astray() {
		let mut files = FACTORY.to_vec();
		files.extend([
			(
				"plans/started/kiosk/index.md",
				"+++\n[Goal]\nparent = \"elsewhere\"\n+++\n\n# Kiosk\n",
			),
			(
				"plans/started/left/index.md",
				"+++\n[Goal]\nparent = \"right\"\n+++\n\n# Left\n",
			),
			(
				"plans/started/right/index.md",
				"+++\n[Goal]\nparent = \"left\"\n+++\n\n# Right\n",
			),
			(
				"plans/approved/voice/index.md",
				"+++\n[Goal]\nwaits = []\n+++\n\n# Voice\n",
			),
			(
				"plans/approved/unsaid/index.md",
				"+++\n[Goal]\nphase = \"1\"\n+++\n\n# Unsaid\n",
			),
			("plans/approved/bare/index.md", "# Bare\n"),
		]);
		let mut get = serve(&files).await;
		get("/plans/started/kiosk")
			.await
			.xpect_contains("Parent goal")
			.xpect_contains("<span>elsewhere</span>");
		get("/board")
			.await
			.xpect_contains("part of left")
			.xpect_contains("part of right")
			.xpect_contains("ready")
			.xpect_contains("waits not said")
			.xpect_contains("goal not read");
	}
}
