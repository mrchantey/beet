use crate::prelude::*;
use beet_core::prelude::*;

/// Reads documents as scenes and builds them: the base formats, every type
/// markup and HTML's own elements write, and the [`SceneDocument`] sync.
///
/// The formats are registered behind any already there
/// ([`DocParsers::register_base`]), so a downstream parser wins whenever it
/// was installed:
///
/// ```text
/// application/json,                       a scene body when the root object
/// application/postcard, application/toml  carries `$type: org.beet.scene#body`,
///                                         else one entity holding the `Value`
/// text/javascript                         one entity carrying `RunScript`, the
///                                         source as its `Value`
/// text/plain, any other text type         one entity holding the text
/// application/vnd.beet.bsx, text/html,    a scene body (`bsx`)
/// application/xml
/// text/markdown, text/mdx                 a scene body (`markdown`)
/// ```
///
/// An [`Instance`] builds nothing until [`SceneStorePlugin`] binds it to the
/// scene it names.
#[derive(Default)]
pub struct ScenePlugin;

impl ScenePlugin {
	/// The base formats alone, for a caller with no `App`.
	pub fn parsers() -> DocParsers {
		let mut parsers = DocParsers::default();
		Self::register_formats(&mut parsers);
		parsers
	}

	/// Register the base formats behind any `parsers` holds.
	fn register_formats(parsers: &mut DocParsers) {
		#[cfg(feature = "markdown")]
		parsers
			.register_base(MarkdownParser::mdx())
			.register_base(MarkdownParser::new());
		// a directive installed first registered the parser it extends
		#[cfg(feature = "bsx")]
		if parsers.get::<BsxParser>().is_none() {
			parsers.register_base(BsxParser::default());
		}
		#[cfg(feature = "rust")]
		parsers.register_base(RustParser);
		parsers
			.register_base(StructuredParser)
			.register_base(ScriptParser)
			.register_base(PlainTextParser::default());
	}
}

impl Plugin for ScenePlugin {
	fn build(&self, app: &mut App) {
		// a compile reads the entry's `<Package>`, which would otherwise be held
		// unregistered and publish a package of no version or runtimes
		#[cfg(feature = "compile")]
		app.install_types::<PackageTypesPlugin>();
		app.install_types::<(CorePlugin, TemplatePlugin, DocMetaPlugin)>()
			.init_resource::<BsxConditions>()
			.insert_resource(SceneBodyBuilder::new(|body, path, cx| {
				DynamicTemplate::reflect_document(
					cx.entity.world(),
					body,
					path,
				)?
				.xmap(|template| template.build_template(cx))
			}))
			// what markup, a directive or an element of HTML's builds into,
			// resolved by name, so a document reads with nothing else installed
			.register_type::<ChildOf>()
			.register_type::<FieldRef>()
			.register_type::<SourceFieldRef>()
			.register_type::<ResourceFieldRef>()
			.register_type::<ReflectFieldRef>()
			.register_type::<FieldScope>()
			.register_type::<ReactiveChildren>()
			.register_type::<Show>()
			.register_type::<Cfg>()
			.register_type::<CfgExcluded>()
			.add_systems(
				RecordSync,
				crate::body::sync_scene_documents.in_set(RecordSyncSet::Apply),
			);
		#[cfg(feature = "rust")]
		app.register_type::<Symbol>();
		Self::register_formats(
			&mut app.world_mut().get_resource_or_init::<DocParsers>(),
		);
	}
}

/// Activates the scenes a tree uses: each [`Instance`] bound through the
/// [`LinkedPackage`] above it, and every instance reloaded as its package changes
/// ([`PackageWatchPlugin`]), a scene a [`SceneDocument`] edits written where
/// its package is read from, each inline record kept by its place
/// ([`LayeredRecord`]), each named record kept by collection and key, each
/// list of records and files listed with its verbs ([`RecordRows`]), and
/// every layer above what a package shows laid over each scene built
/// ([`SceneLayers`]).
///
/// An edit is stored behind the update it was made in, so a native runtime that
/// exits waits for those on their way, what somebody connected saved before
/// signing in among them, no longer than
/// [`WRITES_WITHIN`](Self::WRITES_WITHIN). A page a browser closes waits for
/// nothing.
#[derive(Default)]
pub struct SceneStorePlugin;

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
impl SceneStorePlugin {
	/// How long an exit waits for edits to be stored, ie by a space over a
	/// network that answers nothing.
	pub const WRITES_WITHIN: Duration = Duration::from_secs(5);

	/// System: stores every edit before the runtime ends, one made in this
	/// very update among them.
	fn finish_writes(world: &mut World) {
		RecordSync::settle(world);
		let finished = WakeRunnerPlugin::serve_until(
			world,
			Self::WRITES_WITHIN,
			|world| {
				let records = RecordWrites::have_landed(world);
				// one landed in a session is on its way to an account
				#[cfg(feature = "json")]
				let records = records && SessionBringer::have_landed(world);
				crate::body::scene_documents_written(world) && records
			},
		);
		if !finished {
			error!(
				"an edit is lost: it was not stored within {:?} of the exit",
				Self::WRITES_WITHIN
			);
		}
	}
}

impl Plugin for SceneStorePlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(ScenePlugin, PackageTypesPlugin)>()
			.install_types::<AsyncPlugin>()
			.install_types::<PackageWatchPlugin>()
			.init_resource::<PrefabCache>()
			.add_observer(crate::instance::activate_on_insert)
			.add_observer(crate::instance::release_held_reloads)
			.add_observer(crate::instance::scope_slotted)
			.add_observer(LinkedPackage::land_documents)
			.add_observer(crate::load::load_located_scenes)
			.add_observer(AccountIdentities::declared)
			.add_observer(AccountIdentities::relinked)
			.init_resource::<RecordOrphans>()
			.init_resource::<RecordWrites>()
			.init_resource::<RecordFailures>()
			.init_resource::<SceneLayers>()
			.add_systems(Startup, SceneLayers::follow_other_runtimes)
			.add_observer(SceneLayers::tables_written)
			.register_type::<RecordRows>()
			.add_observer(LayeredRecord::mark_bound)
			.add_observer(LayeredRecord::unmark_unbound)
			.add_observer(RecordRows::list_on_labels)
			.add_observer(FollowedCollection::changed)
			.add_observer(FollowedCollection::given)
			.add_observer(RecordRows::create)
			.add_observer(RecordRows::delete)
			.add_observer(RecordRows::open)
			.add_observer(RecordRows::rename)
			.add_observer(RecordRows::save_as)
			.add_observer(RecordRows::revert)
			.add_observer(RecordRows::commit)
			.register_type::<Draft>()
			.add_observer(Draft::save)
			.add_observer(Draft::discard)
			.add_observer(RecordRecovery::reset)
			.add_observer(RecordRecovery::export)
			.add_observer(PermissionRequest::authorize)
			.add_observer(crate::instance::SpaceVerbs::reset)
			.add_observer(crate::instance::SpaceVerbs::sync)
			.add_observer(crate::instance::HeldVerbs::user_account_changed)
			.register_type::<beet_net::prelude::RecordParams>()
			.register_type::<beet_net::prelude::RecordParamsSites>()
			.add_observer(
				crate::instance::RecordParamsBinder::record_params_inserted,
			)
			.add_observer(crate::instance::RecordParamsBinder::record_inserted)
			// a record is placed inside the sync pass, so a settle, and the
			// render after it, waits on the read of its layers it starts
			.add_systems(
				RecordSync,
				(
					// and a scene's layers for the same reason
					SceneLayers::lay,
					LayeredRecord::place_added,
					crate::instance::NamedRecords::place_added,
				)
					.in_set(RecordSyncSet::Read),
			)
			// and a control is hidden in the pass its record is bound
			.add_systems(
				RecordSync,
				crate::instance::HeldVerbs::ask_changed
					.in_set(RecordSyncSet::Write),
			)
			.add_systems(
				Update,
				(RecordRows::list_added, RecordRows::list_on_refresh),
			)
			.add_systems(
				PostUpdate,
				(
					crate::body::write_scene_documents,
					LayeredRecord::store_changed,
					RecordOrphans::check.run_if(RecordOrphans::is_waiting),
				),
			);
		#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
		app.add_systems(
			Last,
			Self::finish_writes.before(AppExitSet).run_if(
				bevy::ecs::schedule::common_conditions::on_message::<AppExit>,
			),
		);
		#[cfg(feature = "json")]
		app.register_type::<PackageSpaceStore>()
			.add_systems(Update, AccountTables::tell_refusal)
			.add_observer(PackageSpaceStore::user_account_changed)
			.add_observer(
				AccountTables::landed::<beet_net::prelude::UserTableStore>,
			)
			.add_observer(
				AccountTables::landed::<beet_net::prelude::HomeTableStore>,
			)
			.register_type::<KeptRecords>()
			.add_observer(
				RuntimeFollower::landed::<beet_net::prelude::UserTableStore>,
			)
			.add_observer(
				RuntimeFollower::landed::<beet_net::prelude::DeviceTablesOf>,
			)
			.add_observer(
				AccountTables::landed::<beet_net::prelude::DeviceTablesOf>,
			)
			.add_observer(LandDeviceTables::opened)
			.add_observer(LandDeviceTables::linked)
			.add_observer(LandDeviceTables::closed)
			.add_observer(crate::instance::SpaceVerbs::move_records)
			.add_observer(crate::instance::SpaceVerbs::copy)
			.add_observer(crate::instance::SpaceVerbs::erase)
			.add_observer(crate::instance::SpaceVerbs::let_background)
			.add_observer(crate::instance::SpaceVerbs::keep)
			.add_observer(MoveRequest::carry)
			.add_observer(PackageMoves::space_landed)
			.add_observer(PackageMoves::user_account_changed);
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Every type this crate's plugins register is named by a def id of its
	/// own.
	#[beet_core::test]
	fn names_every_stored_type_apart() {
		test_ext::def_ids_apart((AsyncPlugin, RecordPlugin, SceneStorePlugin))
			.unwrap();
	}
}
