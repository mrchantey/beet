//! [`PlanGoals`]: a plan's page linking its parent goal and listing its
//! child goals, each read from a plan's [`Goal`]. A plan is the factory's
//! interim shape of a goal, scheduled for deletion ([crate docs](crate)).
use crate::prelude::*;
use beet_router::prelude::*;
use beet_scene::prelude::*;

/// The parent goal and child goals of the plan whose page this is, each
/// linked to its page: the parent its own [`Goal::parent`] names, the
/// children every plan naming it, in path order. Renders nothing on a page
/// that is no plan's, so a layout places it on every page.
///
/// ```bsx
/// <PlanGoals/>
/// ```
///
/// Read as the page builds, so a plan synced from another machine shows on
/// the next refresh. Builds inside a route render, reading
/// [`RequestContext`] for the page it is placed on.
#[template(system)]
pub fn PlanGoals(
	stack: Res<RequestContextStack>,
	linked: LinkedPackageQuery,
	pages: DocumentPages,
) -> Result<impl Bundle> {
	let cx = stack.current()?;
	let Some(plan) = pages.document(cx.route()).and_then(PlanIndex::parse)
	else {
		return rsx! {}.xok();
	};
	let linked = linked.get(cx.route())?;
	let goals = Goals::read(linked.package());
	let served = pages.pages(cx.router());
	let parent = goals
		.find(plan.name())
		.and_then(|(_, goal)| goal.parent.as_ref())
		.map(|name| {
			let link = GoalLink::named(name, &goals, &served).markup();
			rsx! { <p>"Parent goal: "{link}</p> }
		});
	let children = goals
		.children(plan.name())
		.map(|(child, _)| {
			let state = child.state.as_str();
			let link = GoalLink::new(child, &served).markup();
			rsx! { <li>{link}" "{state}</li> }
		})
		.collect::<Vec<_>>();
	let children = (!children.is_empty())
		.then(|| rsx! { <p>"Child goals:"</p><ul>{children}</ul> });
	let goals = Snippet::from_bundle((
		Element::new("nav"),
		Classes::new([PLAN_GOALS]),
		rsx! { {parent}{children} },
	));
	rsx! { {goals} }.xok()
}

/// A goal as a page links it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GoalLink {
	/// The goal's name, ie `factory-chat`.
	pub name: SmolStr,
	/// Its page's site-rooted url, ie `/plans/started/factory-chat`.
	pub url: Option<String>,
}

impl GoalLink {
	/// The goal of `plan`, linked where its document is among those `served`.
	pub fn new(
		plan: &PlanIndex,
		served: &HashMap<FwdPath, DocumentPage>,
	) -> Self {
		Self {
			name: plan.name().into(),
			url: served.get(&plan.document).map(DocumentPage::url),
		}
	}

	/// The goal called `name`, with no link where `goals` holds none.
	pub fn named(
		name: &str,
		goals: &Goals,
		served: &HashMap<FwdPath, DocumentPage>,
	) -> Self {
		match goals.find(name) {
			Some((plan, _)) => Self::new(plan, served),
			None => Self {
				name: name.into(),
				url: None,
			},
		}
	}

	/// The goal's name, linked to its page where one serves it.
	pub fn markup(self) -> Snippet {
		let name = self.name;
		match self.url {
			Some(href) => {
				Snippet::from_bundle(rsx! { <a href=href>{name}</a> })
			}
			None => Snippet::from_bundle(rsx! { <span>{name}</span> }),
		}
	}
}
