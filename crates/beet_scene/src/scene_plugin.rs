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
			.init_resource::<RecordOrphans>()
			.init_resource::<RecordWrites>()
			.init_resource::<RecordFailures>()
			.init_resource::<SceneLayers>()
			.add_systems(Startup, SceneLayers::follow_other_runtimes)
			.add_observer(SceneLayers::tables_written)
			.add_observer(LayeredRecord::mark_bound)
			.add_observer(LayeredRecord::unmark_unbound)
			// names every build registers so a saved scene resolves them, their
			// behavior landing only with the `records` feature (`RecordsPlugin`)
			.register_type::<RecordRows>()
			.register_type::<Draft>()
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
			.add_systems(
				PostUpdate,
				(
					LayeredRecord::store_changed,
					RecordOrphans::check.run_if(RecordOrphans::is_waiting),
				),
			);
		// Listing, editing, sharing and syncing a package's records is its own
		// cargo feature, so a runtime whose documents name none of it links none
		// of what serves it. A derived runtime takes the feature from its
		// documents (`ReflectCargoFeature`), every name stays registered where
		// it is built, and `web_ui` and the defaults go on holding it.
		#[cfg(feature = "records")]
		app.install(
			// names every build registers that do nothing without the feature:
			// a scene holding any of them derives `records`
			CargoFeature::<RecordsPlugin>::new("records")
				.with_behavior_of::<RecordRows>()
				.with_behavior_of::<Draft>()
				.with_behavior_of::<Collection>()
				.with_behavior_of::<SignIn>(),
		);
		// Without the feature the record verbs a script or a page can still
		// fire reach no machinery. Rather than vanish, each answers by naming
		// the feature it needs, on the page (`UserSaveFailed` shows a toast the
		// `scene` feature holds, feature or not) and in the console.
		#[cfg(not(feature = "records"))]
		{
			macro_rules! names_the_feature {
				($($verb:ty),* $(,)?) => {$(
					app.add_observer(|ev: On<$verb>, mut commands: Commands| {
						let entity = ev.event().entity;
						commands.queue(move |world: &mut World| {
							Self::records_feature_missing(world, entity)
						});
					});
				)*};
			}
			names_the_feature!(
				CreateRecord,
				DeleteRecord,
				RestoreRecord,
				OpenRecord,
				RenameRecord,
				SaveRecordAs,
				RevertRecord,
				CommitRecord,
				ResetRecord,
				SaveDraft,
				DiscardDraft,
			);
			// a sign in also awaits an answer, so its reply carries the same
			// by-name error, not the generic one an unclaimed reply gives
			app.add_observer(|ev: On<SignIn>, mut commands: Commands| {
				ev.event().reply.refuse_unclaimed(Self::RECORDS_MISSING);
				let entity = ev.event().entity;
				commands.queue(move |world: &mut World| {
					Self::records_feature_missing(world, entity)
				});
			});
			// a native binary derives no feature, so a package that declares a
			// collection into one built without `records` keeps nothing its
			// users save for it: say so as it loads, not only when a later verb
			// is fired, since a quietly unkept arrangement gives no other sign
			app.add_observer(
				|ev: On<Insert<Collections>>,
				 collections: Query<&Collections>,
				 mut told: Local<bool>,
				 mut commands: Commands| {
					if *told {
						return;
					}
					let entity = ev.event_target();
					let Ok(decls) = collections.get(entity) else {
						return;
					};
					if decls.0.is_empty() {
						return;
					}
					*told = true;
					commands.queue(move |world: &mut World| {
						Self::collection_needs_records(world, entity)
					});
				},
			);
		}
	}
}

#[cfg(not(feature = "records"))]
impl SceneStorePlugin {
	/// What a build without the `records` feature says when a record verb
	/// reaches it: the feature it lacks, and how to get it.
	const RECORDS_MISSING: &'static str = "this runtime was built without the `records` feature, so it cannot \
		 list, edit, share or sync records; rebuild with `records` (a feature \
		 set that holds it, ie `web_ui`, or `--features records`)";

	/// What this build says as a package that declares a `<Collection>` loads:
	/// nothing its users keep for it is kept, named as it loads.
	const COLLECTION_NEEDS_RECORDS: &'static str = "this package declares a `<Collection>`, but the runtime was built \
		 without the `records` feature, so nothing its users keep for it is \
		 kept; rebuild with `records` (a feature set that holds it, ie \
		 `web_ui`, or `--features records`), or run a derived runtime, which \
		 takes the feature from the package's `<Collection>`";

	/// Tell `entity`'s user, on the page and in the console, that the verb they
	/// fired needs the `records` feature this build left out.
	fn records_feature_missing(world: &mut World, entity: Entity) {
		UserSaveFailed::raise(
			world,
			entity,
			bevyhow!("{}", Self::RECORDS_MISSING),
		);
	}

	/// Tell the user, on the page and in the console, that a collection the
	/// package loaded needs the `records` feature this build left out.
	fn collection_needs_records(world: &mut World, entity: Entity) {
		UserSaveFailed::raise(
			world,
			entity,
			bevyhow!("{}", Self::COLLECTION_NEEDS_RECORDS),
		);
	}
}

/// Lists, edits, shares and syncs a package's records, the behavior
/// [`SceneStorePlugin`] holds behind the `records` feature: the record-row
/// verbs ([`RecordRows`]), drafts ([`Draft`]), recovery, permissions, and the
/// account, space and device-table sync. A runtime that keeps only an inline
/// record, ie a single `$record:count`, needs none of it.
///
/// An edit is stored behind the update it was made in, so a native runtime that
/// exits waits for those on their way, what somebody connected saved before
/// signing in among them, no longer than
/// [`WRITES_WITHIN`](Self::WRITES_WITHIN). A page a browser closes waits for
/// nothing.
#[cfg(feature = "records")]
#[derive(Default)]
pub struct RecordsPlugin;

#[cfg(all(feature = "records", feature = "std", not(target_arch = "wasm32")))]
impl RecordsPlugin {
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

#[cfg(feature = "records")]
impl Plugin for RecordsPlugin {
	fn build(&self, app: &mut App) {
		// `RecordRows` and `Draft` are registered as names by `SceneStorePlugin`;
		// here they gain their behavior.
		app.add_observer(AccountIdentities::declared)
			.add_observer(AccountIdentities::relinked)
			.add_observer(RecordRows::list_on_labels)
			.add_observer(FollowedCollection::changed)
			.add_observer(FollowedCollection::given)
			.add_observer(RecordRows::create)
			.add_observer(RecordRows::delete)
			.add_observer(RecordRows::restore)
			.add_observer(RecordRows::open)
			.add_observer(RecordRows::rename)
			.add_observer(RecordRows::save_as)
			.add_observer(RecordRows::revert)
			.add_observer(RecordRows::commit)
			.add_observer(Draft::save)
			.add_observer(Draft::discard)
			.add_observer(RecordRecovery::reset)
			.add_observer(RecordRecovery::export)
			.add_observer(PermissionRequest::authorize)
			.add_observer(crate::instance::SpaceVerbs::reset)
			.add_observer(crate::instance::SpaceVerbs::sync)
			.add_observer(crate::instance::HeldVerbs::user_account_changed)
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
			.add_systems(PostUpdate, crate::body::write_scene_documents);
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
			.add_observer(LostWork::landed::<beet_net::prelude::UserTableStore>)
			.add_observer(LostWork::landed::<beet_net::prelude::HomeTableStore>)
			.add_observer(LostWork::landed::<beet_net::prelude::DeviceTablesOf>)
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

/// A build without the `records` feature answers a record verb by naming it,
/// rather than letting the verb vanish.
#[cfg(all(test, not(feature = "records")))]
mod records_off {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// What reached the page, ie the toast a `UserSaveFailed` drives.
	#[derive(Default, Resource)]
	struct PageErrors(Vec<String>);

	/// A store world watching both surfaces: the page (`UserSaveFailed`) and
	/// the console (`RaisedErrors`).
	fn world() -> World {
		let mut world = SceneStorePlugin::world();
		world.init_resource::<PageErrors>();
		world.add_observer(
			|ev: On<UserSaveFailed>, mut page: ResMut<PageErrors>| {
				page.0.push(ev.event().error.to_string());
			},
		);
		RaisedErrors::record(&mut world);
		world
	}

	/// A fire-and-forget verb names the feature on both surfaces.
	#[beet_core::test]
	fn a_verb_names_the_missing_feature() {
		let mut world = world();
		let entity = world.spawn_empty().id();
		world
			.entity_mut(entity)
			.trigger(|entity| DeleteRecord { entity });
		world.flush();
		world
			.resource::<PageErrors>()
			.0
			.join(" ")
			.xpect_contains("`records` feature");
		RaisedErrors::take()
			.xfmt_debug()
			.xpect_contains("`records` feature");
	}

	/// A sign in answers its awaiting caller with the same by-name error, and
	/// tells the page.
	#[beet_core::test]
	async fn a_sign_in_answers_by_naming_the_feature() {
		let mut world = world();
		let entity = world.spawn_empty().id();
		let (ev, reply) = SignIn::new(entity, "someone.example");
		world.entity_mut(entity).trigger(move |_| ev);
		world.flush();
		reply
			.answer()
			.await
			.unwrap()
			.unwrap_err()
			.to_string()
			.xpect_contains("`records` feature");
		world
			.resource::<PageErrors>()
			.0
			.join(" ")
			.xpect_contains("`records` feature");
	}

	/// A package that declares a collection names the feature as it loads, on
	/// both surfaces, without waiting for a verb, since nothing else would
	/// show a native runtime quietly keeping none of it.
	#[beet_core::test]
	fn a_loaded_collection_names_the_missing_feature() {
		let mut world = world();
		let decl = CollectionDecl::table(
			nsid!("org.beet.beetmania.todo"),
			RecordKeyKind::Tid,
			ValueSchema::default(),
		);
		world.spawn(Collections(vec![decl]));
		world.flush();
		world
			.resource::<PageErrors>()
			.0
			.join(" ")
			.xpect_contains("`records` feature");
		RaisedErrors::take()
			.xfmt_debug()
			.xpect_contains("`records` feature");
	}
}
