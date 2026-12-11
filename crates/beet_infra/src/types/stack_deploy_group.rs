//! [`StackDeployGroup`]: the group a stack's `deploy` verb runs.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;

/// Finds the group a stack's `deploy` verb runs, the forward group
/// `<DeployRoutes/>` names: what a verb re-minting a secret runs, and what a
/// render checks a declaration's mint step is in.
#[derive(SystemParam)]
pub struct StackDeployGroup<'w, 's> {
	stacks: StackQuery<'w, 's>,
	routes: Query<
		'w,
		's,
		(
			Entity,
			&'static PathPartial,
			&'static RunGroup<Request, Response>,
		),
		With<ExchangeGroup>,
	>,
	members: GroupMembers<'w, 's>,
}

impl StackDeployGroup<'_, '_> {
	/// The `deploy` route under `entity`'s stack.
	///
	/// ## Errors
	/// Errors when the stack has no `deploy` route.
	pub fn route(&self, entity: Entity) -> Result<Entity> {
		self.find(entity).map(|(route, _)| route)
	}

	/// Every step of `entity`'s stack's `deploy` group, in run order.
	///
	/// ## Errors
	/// Errors when the stack has no `deploy` route, or its group does not
	/// flatten.
	pub fn steps(&self, entity: Entity) -> Result<Vec<Entity>> {
		let (_, group) = self.find(entity)?;
		self.members.flatten::<Request, Outcome<Request, Response>>(
			group,
			BypassErrors(ChildError::NO_ACTION | ChildError::ACTION_MISMATCH),
		)
	}

	/// The `deploy` route and the group it runs.
	fn find(&self, entity: Entity) -> Result<(Entity, Entity)> {
		let declared = self.stacks.declared(entity)?;
		self.routes
			.iter()
			.filter(|(route, ..)| declared.contains(route))
			.find(|(_, path, group)| {
				!group.reverse
					&& path
						.segments
						.last()
						.is_some_and(|segment| segment.to_string() == "deploy")
			})
			.map(|(route, _, group)| (route, group.group.unwrap_or(route)))
			.ok_or_else(|| {
				bevyhow!(
					"this stack has no `deploy` route: author \
					 `<DeployRoutes deploy={{$entity:up}} destroy={{$entity:down}}/>`"
				)
			})
	}
}

#[cfg(test)]
impl StackDeployGroup<'_, '_> {
	/// Spawn under `parent` a `deploy` route running a fresh group, as
	/// `<DeployRoutes/>` does, answering the group a test enrolls its steps
	/// in, in order.
	pub(crate) fn spawn_test(parent: &mut ChildSpawner) -> Entity {
		let group = parent.spawn(Group).id();
		parent.spawn((
			PathPartial::new("deploy"),
			ExchangeGroup::default(),
			RunGroup::<Request, Response>::new(group),
		));
		group
	}
}
