//! [`PlanGoals`]: a plan's page linking its parent goal and listing its
//! child goals, each read from a plan's `Parent:` line. A plan is the
//! factory's interim shape of a goal, scheduled for deletion
//! ([crate docs](crate)).
use crate::prelude::*;
use beet_router::prelude::*;
use beet_scene::prelude::*;

/// The parent goal and child goals of the plan whose page this is, each
/// linked to its page: the parent its own `Parent:` line names, the children
/// every plan whose `Parent:` line names it, in path order. Renders nothing
/// on a page that is no plan's, so a layout places it on every page.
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
	let cx = stack.current();
	let Some(plan) = pages.document(cx.route()).and_then(PlanIndex::parse)
	else {
		return rsx! {}.xok();
	};
	let linked = linked.get(cx.route())?;
	let served = pages.pages(cx.router());
	// every plan, each with its page's url where one serves it
	let plans =
		PlanIndex::all(linked.package().files().scenes().map(|(path, _)| path))
			.into_iter()
			.map(|plan| ReadPlan {
				url: served.get(&plan.document).map(DocumentPage::url),
				plan,
				text: None,
			})
			.collect::<Vec<_>>();
	let goals = Snippet::from_bundle((
		Element::new("nav"),
		Classes::new([PLAN_GOALS]),
		OnSpawn::new(move |entity: &mut EntityWorldMut| -> Result {
			TemplatePending::park_task(
				entity,
				PendingKind::Structural,
				"<PlanGoals/>",
				move |entity, guard| {
					GoalFamily::load(plan, plans, entity, guard)
				},
			)
		}),
	));
	rsx! { {goals} }.xok()
}

/// A plan as [`PlanGoals`] reads it.
#[derive(Debug, Clone)]
struct ReadPlan {
	plan: PlanIndex,
	/// Its page's site-rooted url, `None` where no page serves it.
	url: Option<String>,
	/// Its index's text, `None` until read or where it does not read.
	text: Option<String>,
}

impl ReadPlan {
	/// The goal its `Parent:` line names.
	fn parent(&self) -> Option<&str> {
		self.text.as_deref().and_then(PlanIndex::parent)
	}

	fn link(&self) -> GoalLink {
		GoalLink {
			name: self.plan.name().to_string(),
			state: Some(self.plan.state),
			url: self.url.clone(),
		}
	}
}

/// A plan's parent goal and its child goals, as [`PlanGoals`] shows them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct GoalFamily {
	/// The goal the plan's `Parent:` line names, `None` where it names none.
	parent: Option<GoalLink>,
	/// Every plan whose `Parent:` line names this one, in path order.
	children: Vec<GoalLink>,
}

/// A goal as a page links it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct GoalLink {
	/// The plan's name, ie `factory-chat`.
	name: String,
	/// Where it stands, `None` for a parent no plan in the factory is.
	state: Option<PlanState>,
	/// Its page's site-rooted url, ie `/plans/started/factory-chat`.
	url: Option<String>,
}

impl GoalFamily {
	/// The family of `plan` among `plans`, read.
	fn new(plan: &PlanIndex, plans: &[ReadPlan]) -> Self {
		let parent = plans
			.iter()
			.find(|other| other.plan.document == plan.document)
			.and_then(ReadPlan::parent)
			.map(|name| {
				plans
					.iter()
					.find(|other| other.plan.name() == name)
					.map(ReadPlan::link)
					.unwrap_or_else(|| GoalLink {
						name: name.to_string(),
						state: None,
						url: None,
					})
			});
		let children = plans
			.iter()
			.filter(|other| other.parent() == Some(plan.name()))
			.map(ReadPlan::link)
			.collect();
		Self { parent, children }
	}

	/// Read every plan's index from the package of `entity`, spawn the
	/// family of `plan` under it, then resolve the dependency.
	async fn load(
		plan: PlanIndex,
		plans: Vec<ReadPlan>,
		entity: AsyncEntity,
		guard: PendingGuard,
	) {
		let read = Self::read(&entity, plans).await;
		let id = entity.id();
		entity
			.world()
			.with(move |world: &mut World| {
				// a failure rides `TemplateError` like any build failure
				match (read, world.get_entity_mut(id)) {
					(Ok(plans), Ok(mut entity)) => {
						let family = Self::new(&plan, &plans);
						entity.with_child(family.markup());
					}
					(Err(err), Ok(mut entity)) => {
						entity.insert(TemplateError::new(err));
					}
					// the page was released before the read landed
					(_, Err(_)) => {}
				}
				guard.resolve(world);
			})
			.await;
	}

	/// Each of `plans` with its index's text, from the package of `entity`.
	async fn read(
		entity: &AsyncEntity,
		plans: Vec<ReadPlan>,
	) -> Result<Vec<ReadPlan>> {
		let linked = entity
			.with_state::<LinkedPackageQuery, _>(|entity, linked| {
				linked.get(entity)
			})
			.await??;
		let mut read = Vec::with_capacity(plans.len());
		for mut plan in plans {
			plan.text = linked
				.store()
				.get_media(&plan.plan.document)
				.await
				.ok()
				.and_then(|bytes| bytes.as_utf8().ok().map(str::to_string));
			read.push(plan);
		}
		read.xok()
	}

	/// The family as markup: a line linking the parent, then a list of the
	/// children, each beside its state, nothing for either where it is
	/// empty.
	fn markup(&self) -> impl Bundle {
		let parent = self.parent.as_ref().map(|parent| {
			let link = parent.markup();
			rsx! { <p>"Parent goal: "{link}</p> }
		});
		let children = (!self.children.is_empty()).then(|| {
			let items = self
				.children
				.iter()
				.map(|child| {
					let link = child.markup();
					let state = child
						.state
						.map(|state| state.as_str())
						.unwrap_or_default();
					rsx! { <li>{link}" "{state}</li> }
				})
				.collect::<Vec<_>>();
			rsx! { <p>"Child goals:"</p><ul>{items}</ul> }
		});
		rsx! { {parent}{children} }
	}
}

impl GoalLink {
	/// The goal's name, linked to its page where one serves it.
	fn markup(&self) -> Snippet {
		let name = self.name.clone();
		match self.url.clone() {
			Some(href) => {
				Snippet::from_bundle(rsx! { <a href=href>{name}</a> })
			}
			None => Snippet::from_bundle(rsx! { <span>{name}</span> }),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn plan(path: &str, text: &str) -> ReadPlan {
		let plan = PlanIndex::parse(&FwdPath::new(path).unwrap()).unwrap();
		ReadPlan {
			url: Some(format!("/{}", plan.document.parent().unwrap())),
			plan,
			text: Some(text.to_string()),
		}
	}

	#[beet_core::test]
	fn links_the_parent_and_lists_the_children() {
		let plans = vec![
			plan(
				"plans/approved/chat/index.md",
				"# Chat\n\nParent: factory\n",
			),
			plan("plans/started/factory/index.md", "# Factory\n"),
			plan(
				"plans/started/review/index.md",
				"# Review\n\nParent: factory\n",
			),
			plan("plans/started/voice/index.md", "# Voice\n"),
		];
		let family = GoalFamily::new(&plans[1].plan, &plans);
		family.parent.xpect_none();
		family
			.children
			.iter()
			.map(|child| {
				(child.name.as_str(), child.state, child.url.as_deref())
			})
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				(
					"chat",
					Some(PlanState::Approved),
					Some("/plans/approved/chat"),
				),
				(
					"review",
					Some(PlanState::Started),
					Some("/plans/started/review"),
				),
			]);
		let family = GoalFamily::new(&plans[0].plan, &plans);
		family.parent.unwrap().xpect_eq(GoalLink {
			name: "factory".into(),
			state: Some(PlanState::Started),
			url: Some("/plans/started/factory".into()),
		});
		family.children.len().xpect_eq(0);
	}

	/// A parent no plan in the factory is still named, with no link.
	#[beet_core::test]
	fn names_a_parent_held_elsewhere() {
		let plans =
			vec![plan("plans/started/chat/index.md", "Parent: elsewhere\n")];
		GoalFamily::new(&plans[0].plan, &plans)
			.parent
			.unwrap()
			.xpect_eq(GoalLink {
				name: "elsewhere".into(),
				state: None,
				url: None,
			});
	}
}
