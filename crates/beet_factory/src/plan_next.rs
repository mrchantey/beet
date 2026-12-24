//! A plan's `index.md` ([`PlanIndex`]), where it stands ([`PlanState`]), its
//! Next section, its live state, and [`PlanNexts`], the inbox's list of every
//! started plan's. A plan is the factory's interim shape of a goal, scheduled
//! for deletion ([crate docs](crate)).
use crate::prelude::*;
use beet_router::prelude::*;
use beet_scene::prelude::*;

/// Every started plan's Next section, each under its plan's name linked to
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
	let plans = PlanIndex::started(
		linked.package().files().scenes().map(|(path, _)| path),
	);
	if plans.is_empty() {
		return rsx! { <p>"No plan is started."</p> }.xok();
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

/// A plan's `index.md`, ie `plans/started/folders/index.md`, its state
/// the folder holding it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanIndex {
	/// The plan's `index.md`, a path in the package.
	pub document: FwdPath,
	/// Where the plan stands.
	pub state: PlanState,
}

/// Where a plan stands, the folder under `plans/` holding it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PlanState {
	/// Written, awaiting the operator's approval: `proposed`.
	Proposed,
	/// Approved, awaiting a runner: `approved`.
	Approved,
	/// Holding a runner, working or waiting on a reply: `started`, or
	/// `running` as a factory named it before.
	Started,
	/// Stopped on something outside it: `blocked`.
	Blocked,
	/// Every phase merged: `completed`.
	Completed,
}

impl PlanState {
	/// The state the folder named `folder` holds, `None` for any other
	/// folder.
	pub fn parse(folder: &str) -> Option<Self> {
		match folder {
			"proposed" => Some(Self::Proposed),
			"approved" => Some(Self::Approved),
			"started" | "running" => Some(Self::Started),
			"blocked" => Some(Self::Blocked),
			"completed" => Some(Self::Completed),
			_ => None,
		}
	}

	/// The state's word, ie `started`.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Proposed => "proposed",
			Self::Approved => "approved",
			Self::Started => "started",
			Self::Blocked => "blocked",
			Self::Completed => "completed",
		}
	}
}

impl PlanIndex {
	/// The heading of the section holding the plan's live state.
	pub const NEXT: &'static str = "Next";

	/// The line naming the plan's parent goal, ie `Parent: software-factory`.
	pub const PARENT: &'static str = "Parent:";

	/// The plan `document` is the index of, `None` for any other document.
	pub fn parse(document: &FwdPath) -> Option<Self> {
		let segments = document.segments();
		let [.., plans, state, _plan, "index.md"] = segments.as_slice() else {
			return None;
		};
		(*plans == "plans").then_some(())?;
		Self {
			document: document.clone(),
			state: PlanState::parse(state)?,
		}
		.xsome()
	}

	/// Each plan among `documents`, in path order.
	pub fn all<'a>(
		documents: impl IntoIterator<Item = &'a FwdPath>,
	) -> Vec<Self> {
		let mut plans = documents
			.into_iter()
			.filter_map(Self::parse)
			.collect::<Vec<_>>();
		plans.sort_by(|left, right| left.document.cmp(&right.document));
		plans
	}

	/// Each started plan among `documents`, in path order.
	pub fn started<'a>(
		documents: impl IntoIterator<Item = &'a FwdPath>,
	) -> Vec<Self> {
		Self::all(documents)
			.into_iter()
			.filter(|plan| plan.state == PlanState::Started)
			.collect()
	}

	/// The plan's name, its folder's, ie `folders`.
	pub fn name(&self) -> &str {
		let segments = self.document.segments();
		segments[segments.len() - 2]
	}

	/// The plan as a reader names it, its name led by any folder holding
	/// `plans`, ie `folders`.
	pub fn label(&self) -> String {
		let segments = self.document.segments();
		let count = segments.len();
		let leading = segments[..count - 4].join("/");
		match leading.is_empty() {
			true => self.name().to_string(),
			false => format!("{leading} {}", self.name()),
		}
	}

	/// The parent goal `text`, a plan's index, names on its `Parent:` line
	/// above its first section, `None` where it names none.
	pub fn parent(text: &str) -> Option<&str> {
		text.lines()
			.take_while(|line| !line.starts_with("## "))
			.find_map(|line| line.strip_prefix(Self::PARENT))
			.map(|name| name.trim().trim_matches('`'))
			.filter(|name| !name.is_empty())
	}

	/// The body of `text`'s Next section ([`Self::section`]).
	pub fn next_section(text: &str) -> Option<&str> {
		Self::section(text, Self::NEXT)
	}

	/// The body of the section of `text` headed `## <heading>`, the lines
	/// between it and the next heading of its level or above, a fenced
	/// block's lines never read as one. `None` where it has none.
	pub fn section<'a>(text: &'a str, heading: &str) -> Option<&'a str> {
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
						== heading && trimmed.starts_with("## ") =>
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
			PlanIndex::parse(&fwd_path!("plans/started/folders/index.md"))
				.unwrap();
		plan.state.xpect_eq(PlanState::Started);
		plan.name().xpect_eq("folders");
		plan.label().xpect_eq("folders");
		PlanIndex::parse(&fwd_path!("factory/plans/approved/folders/index.md"))
			.unwrap()
			.label()
			.xpect_eq("factory folders");
		// the word before `started`
		PlanIndex::parse(&fwd_path!("plans/running/folders/index.md"))
			.unwrap()
			.state
			.xpect_eq(PlanState::Started);
		for path in [
			"plans/current/folders/index.md",
			"plans/started/folders/record.md",
			"plans/started/folders/reviews/index.md",
		] {
			PlanIndex::parse(&FwdPath::new(path).unwrap()).xpect_none();
		}
	}

	#[beet_core::test]
	fn lists_the_started() {
		let documents = [
			"plans/started/tools/index.md",
			"plans/approved/chat/index.md",
			"plans/running/folders/index.md",
			"plans/completed/voice/index.md",
		]
		.map(|path| FwdPath::new(path).unwrap());
		PlanIndex::started(&documents)
			.iter()
			.map(PlanIndex::name)
			.collect::<Vec<_>>()
			.xpect_eq(vec!["folders", "tools"]);
	}

	#[beet_core::test]
	fn reads_the_parent() {
		PlanIndex::parent("# Chat\n\nParent: software-factory\n\nwhy\n")
			.xpect_eq(Some("software-factory"));
		PlanIndex::parent("# Chat\n\nParent: `software-factory`\n")
			.xpect_eq(Some("software-factory"));
		// a line in a later section is prose, never the plan's parent
		PlanIndex::parent("# Chat\n\n## Next\n\nParent: other\n").xpect_none();
		PlanIndex::parent("# Chat\n").xpect_none();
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
