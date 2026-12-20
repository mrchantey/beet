//! A current plan's Next section, its live state ([`PlanIndex`]), and
//! [`PlanNexts`], the inbox's list of every one.
use crate::prelude::*;
use beet_router::prelude::*;
use beet_scene::prelude::*;

/// Every current plan's Next section, each under its plan's name linked to
/// the plan's page: what phase runs, where, and what waits on whom.
///
/// ```bsx
/// <PlanNexts/>
/// ```
///
/// Each section is read from the plan's source as the page builds, so a
/// claim synced from another machine shows on the next refresh. A plan whose
/// source does not read, or holds no Next section, renders the refusal in
/// its place, its siblings rendering.
#[template(system)]
pub fn PlanNexts(
	stack: Res<RequestContextStack>,
	linked: LinkedPackageQuery,
	pages: DocumentPages,
) -> Result<impl Bundle> {
	let cx = stack.current();
	let linked = linked.get(cx.route())?;
	let plans = PlanIndex::current(linked.package().scenes().0.keys());
	if plans.is_empty() {
		return rsx! { <p>"No plan is current."</p> }.xok();
	}
	let served = pages.pages(cx.router());
	let items = plans
		.into_iter()
		.map(|plan| {
			let label = plan.label();
			let heading = match served.get(&plan.document) {
				Some(page) => {
					let href = page.url();
					rsx! { <h3><a href=href>{label}</a></h3> }
				}
				None => rsx! { <h3>{label}</h3> },
			};
			let next = Snippet::from_bundle((
				Element::new("div"),
				Classes::new([PLAN_NEXT]),
				OnSpawn::new(move |entity: &mut EntityWorldMut| -> Result {
					TemplatePending::park_task(
						entity,
						PendingKind::Structural,
						"<PlanNexts/>",
						move |entity, guard| plan.load_next(entity, guard),
					)
				}),
			));
			rsx! { <section>{heading}{next}</section> }
		})
		.collect::<Vec<_>>();
	rsx! { {items} }.xok()
}

/// A current plan's `index.md`, ie `beet/plans/current/folders/index.md`
/// under a repository's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanIndex {
	/// The plan's `index.md`, a path in the package.
	pub document: FwdPath,
}

impl PlanIndex {
	/// The heading of the section holding the plan's live state.
	pub const NEXT: &'static str = "Next";

	/// The plan `document` is the index of, `None` for any other document.
	pub fn parse(document: &FwdPath) -> Option<Self> {
		let segments = document.segments();
		let [.., plans, current, _plan, "index.md"] = segments.as_slice()
		else {
			return None;
		};
		(*plans == "plans" && *current == "current").then_some(Self {
			document: document.clone(),
		})
	}

	/// Each current plan among `documents`, in path order.
	pub fn current<'a>(
		documents: impl IntoIterator<Item = &'a FwdPath>,
	) -> Vec<Self> {
		let mut plans = documents
			.into_iter()
			.filter_map(Self::parse)
			.collect::<Vec<_>>();
		plans.sort_by(|left, right| left.document.cmp(&right.document));
		plans
	}

	/// The plan as a reader names it, its repository folder and name, ie
	/// `beet folders`.
	pub fn label(&self) -> String {
		let segments = self.document.segments();
		let count = segments.len();
		let repository = segments[..count - 4].join("/");
		match repository.is_empty() {
			true => segments[count - 2].to_string(),
			false => format!("{repository} {}", segments[count - 2]),
		}
	}

	/// The body of `text`'s Next section, the lines between its `## Next`
	/// heading and the next heading of its level or above, a fenced block's
	/// lines never read as one. `None` where it has none.
	pub fn next_section(text: &str) -> Option<&str> {
		let mut fenced = false;
		let mut start = None;
		let mut offset = 0;
		for line in text.split_inclusive('\n') {
			let trimmed = line.trim_end();
			if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
				fenced = !fenced;
			} else if !fenced
				&& (trimmed.starts_with("# ") || trimmed.starts_with("## "))
			{
				match start {
					Some(start) => return Some(text[start..offset].trim()),
					None if trimmed.trim_start_matches('#').trim()
						== Self::NEXT && trimmed.starts_with("## ") =>
					{
						start = Some(offset + line.len());
					}
					None => {}
				}
			}
			offset += line.len();
		}
		start.map(|start| text[start..].trim())
	}

	/// Read the plan's Next section from the package of `entity` and load it
	/// as markdown under it, then resolve the dependency.
	async fn load_next(self, entity: AsyncEntity, guard: PendingGuard) {
		let section = self.read_next(&entity).await;
		let id = entity.id();
		let document = self.document;
		entity
			.world()
			.with(move |world: &mut World| {
				let loaded = section.and_then(|section| {
					let Ok(entity) = world.get_entity_mut(id) else {
						// the page was released before the read landed
						return Ok(());
					};
					TemplateLoader::new_entity(entity)
						.with_path(document)
						.load(&MediaBytes::new_markdown(section))
						.map(|_| ())
				});
				// a failure rides `TemplateError` like any build failure
				if let Err(err) = loaded
					&& let Ok(mut entity) = world.get_entity_mut(id)
				{
					entity.insert(TemplateError::new(err));
				}
				guard.resolve(world);
			})
			.await;
	}

	/// The plan's Next section, read from the package of `entity`.
	async fn read_next(&self, entity: &AsyncEntity) -> Result<String> {
		let linked = entity
			.with_state::<LinkedPackageQuery, _>(|entity, linked| {
				linked.get(entity)
			})
			.await??;
		let bytes = linked.store().get_media(&self.document).await?;
		Self::next_section(bytes.as_utf8()?)
			.map(str::to_string)
			.ok_or_else(|| {
				bevyhow!(
					"`{}` has no `## {}` section",
					self.document,
					Self::NEXT
				)
			})
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn parses_a_plan() {
		let plan =
			PlanIndex::parse(&fwd_path!("beet/plans/current/folders/index.md"))
				.unwrap();
		plan.label().xpect_eq("beet folders");
		PlanIndex::parse(&fwd_path!("plans/current/folders/index.md"))
			.unwrap()
			.label()
			.xpect_eq("folders");
		for path in [
			"beet/plans/done/folders/index.md",
			"beet/plans/current/folders/record.md",
			"beet/plans/current/folders/reviews/index.md",
		] {
			PlanIndex::parse(&FwdPath::new(path).unwrap()).xpect_none();
		}
	}

	#[beet_core::test]
	fn reads_the_next_section() {
		let text = "# Plan\n\nintro\n\n## Next\n\nPhase: 3\n\n```md\n## not a heading\n```\n\n### Detail\n\nkept\n\n## Phases\n\nnot next\n";
		PlanIndex::next_section(text).xpect_eq(Some(
			"Phase: 3\n\n```md\n## not a heading\n```\n\n### Detail\n\nkept",
		));
		PlanIndex::next_section("# Plan\n\n## Next\n\nlast\n")
			.xpect_eq(Some("last"));
		PlanIndex::next_section("# Plan\n\n## Phases\n").xpect_none();
	}
}
