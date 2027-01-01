//! The [`TemplatePlugin`], registering the template substrate's types.

use crate::prelude::*;

/// Registers the template lifecycle events, slot and pending markers, the
/// [`TemplateError`], the [`Unregistered`] marker, the
/// [`ReflectTemplate`] registry bridge, and the markup node types
/// ([`Element`], [`Attribute`], ..) so a built page dumps and reloads whole.
///
/// A minimal world built from this plugin can `spawn_template`. Mirrors
/// [`RecordPlugin`] in style; the build walker and slot resolution are
/// synchronous over [`EntityWorldMut`]. The one system is the
/// [`sweep_dropped_pending`] backstop, resolving any [`PendingGuard`] dropped
/// unresolved so a lost dependency never hangs a load.
#[derive(Default)]
pub struct TemplatePlugin;

impl Plugin for TemplatePlugin {
	fn build(&self, app: &mut App) {
		app
			// ensure the type registry exists for a template's `install_types`.
			.init_resource::<AppTypeRegistry>()
			// the dropped-guard side channel, shared with every `PendingGuard`.
			.init_resource::<PendingDropQueue>()
			// slot markers, the error path, and the pending-dependency set.
			.register_type::<SlotTarget>()
			.register_type::<SlotChild>()
			.register_type::<TemplatePending>()
			// the marker holding what a loader could not resolve on an entity.
			.register_type::<Unregistered>()
			// a held template subtree, and `Disabled`, plain content an
			// author writes and a save keeps
			.register_type::<Prefab>()
			.register_type::<Disabled>()
			// another document instantiated here, and what a document takes
			.register_type::<Instance>()
			.install(FieldTypes)
			.register_type::<HeldTemplate>()
			// the markup nodes every front-end authors: registered here rather
			// than by a renderer, so a page forked into a scene keeps its
			// elements and attributes whichever binary dumps it
			.register_type::<Element>()
			// a text node, and the whole of a plain text or foreign document
			.register_type::<Value>()
			// a type a scene declares by its schema alone
			.register_type::<DynamicComponent>()
			// a script, and the event a `bx:event:<event>` handler answers
			.register_type::<RunScript>()
			.register_type::<OnEvent>()
			// a subtree that renders but does not behave
			.register_type::<Inert>()
			.register_type::<RequestHost>()
			.register_type::<Comment>()
			.register_type::<Doctype>()
			.register_type::<CData>()
			.register_type::<ProcessingInstruction>()
			.register_type::<Attribute>()
			.register_type::<AttributeOf>()
			.register_type::<Attributes>()
			// a prefab's subtree is held out of every query that does not
			// name it
			.install_types::<Held>()
			.add_systems(Update, sweep_dropped_pending);
	}
}

/// Registers what a package declares and its records are made of: its exports, imports,
/// runtimes, files and load sets.
#[derive(Default)]
pub struct PackageTypesPlugin;

impl Plugin for PackageTypesPlugin {
	#[allow(unused_variables)]
	fn build(&self, app: &mut App) {
		#[cfg(feature = "serde")]
		app.register_type::<LoadRoot>()
			.register_type::<Preload>()
			.register_type::<Provenance>()
			.register_type::<BlobRef>()
			.register_type::<Package>()
			.register_type::<Export>()
			.register_type::<Exports>()
			.register_type::<Dependency>()
			.register_type::<Dependencies>()
			.register_type::<Import>()
			.register_type::<Runtime>()
			.register_type::<ExportRuntimes>()
			.register_type::<EntryRuntimes>()
			.register_type::<EntryUserStore>()
			.register_type::<BootPolicy>()
			.register_type::<RuntimeNeed>()
			.register_type::<Branch>()
			.register_type::<SourceBranch>()
			.register_type::<SourceCommit>()
			.register_type::<EntryDocument>()
			.register_type::<EntrySecrets>()
			.register_type::<PackageIgnore>()
			.register_type::<AutomergeFiles>()
			.register_type::<PackageDrafts>()
			.register_type::<DerivedFolder>()
			.register_type::<DerivedFolders>()
			.register_type::<BackedFolders>()
			.register_type::<FrozenFolders>()
			.register_type::<Collection>()
			.register_type::<Collections>()
			.register_type::<PackageCopy>()
			.register_type::<PackageMember>()
			.register_type::<DocumentGrants>()
			.register_type::<SchemaDef>()
			.register_type::<SchemaDefs>()
			.register_type::<Background>()
			.register_type::<MissingDerivedFiles>()
			.register_type::<CompileWarnings>()
			.register_type::<KeptPatches>()
			.register_type::<CompileWarning>()
			.register_type::<Home>()
			.register_type::<RootFolder>()
			.register_type::<DroppedFolders>()
			.register_type::<Imports>()
			.register_type::<DocumentSchema>()
			.register_type::<Slots>()
			.register_type::<TypeSchemas>();
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[crate::test]
	fn world_can_spawn_template() {
		use bevy::ecs::template::Template;
		use bevy::ecs::template::TemplateContext;

		#[derive(Clone)]
		struct Noop;
		subtree_template!(Noop);
		impl Template for Noop {
			type Output = ();
			fn build_template(&self, _: &mut TemplateContext) -> Result<()> {
				OK
			}
			fn clone_template(&self) -> Self { Self }
		}

		let mut world = TemplatePlugin::world();
		// the minimal world spawns a template without panicking.
		world.spawn_template(Noop).unwrap();
	}

	/// A device loads a document that declares a field, where no package is.
	#[crate::test]
	fn world_holds_field_types() {
		TemplatePlugin::world()
			.resource::<AppTypeRegistry>()
			.read()
			.contains(core::any::TypeId::of::<StringField>())
			.xpect_true();
	}
}
