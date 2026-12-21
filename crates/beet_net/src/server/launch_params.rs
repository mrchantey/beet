//! A launch param a scene binds is declared where the launch request
//! arrives, so `--help` lists it and a strict server accepts it.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::reflect::ReflectComponent;
use bevy::reflect::GetPath;
use bevy::reflect::TypeInfo;
use bevy::reflect::Typed;

/// The extractor every `$param:` binding of a document declares under, so
/// its launch params list as one group.
pub const LAUNCH_PARAMS: &str = "LaunchParams";

/// Observer: a [`ParamRef`] landing declares its param on its document's
/// root, read by every route beneath ([`SubtreeParams`]), once every
/// component beside it has landed.
pub(crate) fn declare_launch_param(
	ev: On<Insert<ParamRef>>,
	build_root: Option<Res<TemplateBuildRoot>>,
	mut commands: Commands,
) {
	let entity = ev.entity;
	let root = build_root.map(|root| root.0).unwrap_or(entity);
	commands.queue(move |world: &mut World| declare(world, entity, root));
}

/// Declare the param of the [`ParamRef`] at `entity` on the root above
/// `root`, typed as the field its sink binds, or as text where it binds none,
/// with its default where it has one.
fn declare(world: &mut World, entity: Entity, root: Entity) {
	let Some(ParamRef { key, default }) =
		world.get::<ParamRef>(entity).cloned()
	else {
		return;
	};
	let info = bound_type(world, entity).unwrap_or(String::type_info());
	let field = match ParamField::optional_of_info(&key, info) {
		Ok(field) => match default {
			Some(default) => field.with_default(default),
			None => field,
		},
		Err(err) => return world.handle_command_error::<ParamRef>(err),
	};
	// the root of the document's lineage, never the global entity it ends at
	let global = world.global().id();
	let Some(root) = AncestorQuery::world_lineage(world, root)
		.into_iter()
		.filter(|ancestor| *ancestor != global)
		.last()
	else {
		return;
	};
	let mut root = world.entity_mut(root);
	let mut fields = root
		.get::<SubtreeParams>()
		.and_then(|list| {
			list.iter()
				.find(|declaration| declaration.name() == LAUNCH_PARAMS)
				.map(|declaration| {
					declaration.fields().cloned().collect::<Vec<_>>()
				})
		})
		.unwrap_or_default();
	if fields.contains(&field) {
		return;
	}
	fields.retain(|existing| existing.key() != field.key());
	fields.push(field);
	ParamsScope::Subtree.push(
		&mut root,
		ParamsDeclaration::named(LAUNCH_PARAMS, fields, false),
	);
}

/// The type of the field the sink beside `entity` binds, `None` where it
/// binds none or the field is unreachable.
fn bound_type(world: &World, entity: Entity) -> Option<&'static TypeInfo> {
	let sink = world.get::<ReflectFieldRef>(entity)?;
	let target = sink.target.resolve(world, entity)?;
	let registry = world.resource::<AppTypeRegistry>().read();
	let registration = world
		.resource::<DefIds>()
		.registration(&registry, &sink.component)
		.ok()
		.flatten()?;
	registration
		.data::<ReflectComponent>()?
		.reflect(world.get_entity(target).ok()?)?
		.reflect_path(reflect_value_ext::field_access(&sink.field).as_str())
		.ok()?
		.get_represented_type_info()
}
