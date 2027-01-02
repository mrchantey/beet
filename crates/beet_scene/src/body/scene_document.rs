//! [`SceneDocument`]: a compiled scene as an editable [`Record`] every live
//! instance of it follows.
//!
//! **Edit the scene, never the world.** A scene document is the
//! [`SceneBody`] shape (`{ resources, entities }`, each entity exactly its
//! component map) held as a [`Value`]: the scene of one document as it stands
//! before anything ran, builders and all, opened from its prefab on whatever
//! entity edits it, never on an instance. An inspector reads and writes that
//! document; [`sync_scene_documents`] plans each change against the scene as
//! it stood, never against the world, and applies it to every live instance of the
//! document in this world by key, through each [`Activation`]'s key map: a
//! changed value reflect-applies into the live component, an added key inserts
//! one, a removed key removes one, a `ChildOf` edit reparents and a removed
//! entity despawns its subtree, so no instance loses its state. A change that passes
//! through a builder is rebuilt instead: an [`Instance`]'s entry rebuilds that
//! instance within each, and a template invocation reloads the document's instances
//! ([`Activation::reload`]).
//!
//! An applied edit is the document's scene at a new content id: held as a
//! prefab, recorded on every instance it was applied to, and written as the
//! patches it needs over the scene its source compiles to, patch records on
//! the branch in the store the runtime writes to
//! ([`LinkedPackage::write_edit`]), so every other runtime reading the
//! package reloads it while the instances here, already showing it, sit out
//! the reload their own write signals.
//!
//! Order rides the document. A `Value` map keeps insertion order, so the
//! document's `entities` are in file order, which is child order; the sync
//! enforces it onto each parent's `Children`.
//!
//! A write that would leave the scene invalid (a cyclic `ChildOf`, a dangling
//! reference, an unregistered component, a value its component rejects) is
//! refused whole: the document is reverted to the scene as it stood and the
//! error names the offence, so no instance is ever half-applied. An unregistered
//! component a load held ([`Unregistered`]) is not a write: it stays in the
//! document untouched until an edit removes it.
//!
//! So is an edit the package does not take, another process serving it
//! ([`PdsHeld`]): the document goes back to the scene the package holds, and
//! keeps the reason for its editor to show ([`SceneDocument::refusal`]).
//!
//! Every applied edit is kept in the document's [`EditHistory`], beside it on
//! its host, so [`SceneDocument::undo`] and [`SceneDocument::redo`] seek it:
//! the scene sampled at the edit before or after, applied as the document's
//! next value as any edit is, recording nothing. The patches written are the
//! history at its cursor, so an undo back to where the editor opened writes
//! the patches it found.

use super::apply_value;
use super::scene_reflect::EntityKeys;
use super::write_resource;
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::entity::EntityMapper;
use bevy::ecs::reflect::ReflectComponent;
use bevy_reflect::PartialReflect;
use bevy_reflect::TypeRegistry;
use core::time::Duration;

/// Why an edit is not in the scene its editor shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditRefusal {
	/// Another process holds the package.
	Held(PdsHeld),
	/// Another process held the package as the edit was made, and has ended.
	Released,
	/// The document moved under the edit, and these of its changes no longer
	/// apply ([`WrittenEdit::dropped`]).
	Moved(Vec<SmolStr>),
}

impl core::fmt::Display for EditRefusal {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Held(held) if held.is_apart => write!(
				f,
				"this process started beside another{}, so it keeps no edit: \
				 edit it there, or start this one again once that has ended",
				held.holder
			),
			Self::Held(held) => write!(
				f,
				"another process{} serves this package, so edit it there or \
				 stop it",
				held.holder
			),
			Self::Released => write!(
				f,
				"another process served this package when it was made and has \
				 ended since, so make it again"
			),
			Self::Moved(dropped) => write!(
				f,
				"the scene was changed elsewhere meanwhile: {}",
				dropped.join(", ")
			),
		}
	}
}

/// Process-wide: why a package did not keep the last edit to each of its
/// documents, keyed by package and path, set as an edit is refused
/// ([`write_scene_documents`]) and taken by the editor opened on that document
/// next ([`SceneDocument::adopt_refusal`]). The editor keeps each refusal on the
/// open document's own host, which a reload replacing the editor despawns, the
/// package's activation root with it; held here off every entity, a refusal
/// still reaches the editor built again, where one kept on either would be lost.
#[derive(Debug, Default, Resource)]
pub struct RefusedEdits(HashMap<(PackageKey, FwdPath), EditRefusal>);

impl RefusedEdits {
	/// Record `refusal` as why the edit to `path` of `package` was not kept.
	#[cfg(feature = "records")]
	fn record(
		world: &mut World,
		package: PackageKey,
		path: FwdPath,
		refusal: EditRefusal,
	) {
		world
			.get_resource_or_insert_with(Self::default)
			.0
			.insert((package, path), refusal);
	}

	/// Clear any refusal held for `path` of `package`, an edit to it landing.
	#[cfg(feature = "records")]
	fn clear(world: &mut World, package: &PackageKey, path: &FwdPath) {
		if let Some(mut refused) = world.get_resource_mut::<Self>() {
			refused.0.remove(&(package.clone(), path.clone()));
		}
	}

	/// Take the refusal held for `path` of `package`, where one is.
	fn take(
		world: &mut World,
		package: &PackageKey,
		path: &FwdPath,
	) -> Option<EditRefusal> {
		world
			.get_resource_mut::<Self>()?
			.0
			.remove(&(package.clone(), path.clone()))
	}
}

/// The scene of the document at [`path`](Self::path) as an editable
/// [`Record`] every live instance of it follows, landed by
/// [`open`](Self::open) beside the [`Record`] and its [`DocumentSchema`]
/// ([`ValueSchema::SCENE`]) on the entity editing it. Every edit to the
/// document reaches each instance in its [`RecordSync`] pass.
#[derive(Component)]
pub struct SceneDocument {
	/// The package the document is of, its [`LinkedPackage::key`].
	package: PackageKey,
	/// The document whose scene this is.
	path: FwdPath,
	/// The content id of the scene `synced` is.
	cid: Cid,
	/// The scene as it stands: the base the next edit is planned against, and
	/// what the document reverts to when an edit is refused.
	synced: Value,
	/// Whether an applied edit has yet to be written.
	unwritten: bool,
	/// Whether a write is in flight.
	writing: bool,
	/// The scene the package holds by the last write that landed, and its
	/// content id: what the document goes back to when one is refused.
	kept: (Value, Cid),
	/// Why the last edit was not kept.
	refusal: Option<EditRefusal>,
	/// The last edit merged into a scene that moved under it, which the
	/// reload its write signals opens.
	merged: Option<MergedEdit>,
}

/// An edit laid over a scene that had moved since it was made.
#[derive(Clone)]
struct MergedEdit {
	/// The scene without the edit.
	before: SceneBody,
	/// The content id of the scene with it.
	shown: Cid,
}

impl SceneDocument {
	/// Open the scene `prefab` holds on `host`, the entity editing it, as it
	/// stands before anything ran, with an [`EditHistory`] of its own.
	///
	/// ## Errors
	/// Errors when the scene does not read as a value.
	pub fn open(
		world: &mut World,
		host: Entity,
		prefab: &InstancePrefab,
	) -> Result {
		let value = prefab.body().to_value()?;
		world.entity_mut(host).insert((
			Record::inline(value.clone()),
			EditHistory::new(prefab.body().clone()),
			DocumentSchema::new(ValueSchema::reference(ValueSchema::SCENE)),
			Self {
				package: prefab.package().clone(),
				path: prefab.path().clone(),
				cid: prefab.cid().clone(),
				kept: (value.clone(), prefab.cid().clone()),
				synced: value,
				unwritten: false,
				writing: false,
				refusal: None,
				merged: None,
			},
		));
		Ok(())
	}

	/// The package the document is of, its [`LinkedPackage::key`].
	pub fn package(&self) -> &PackageKey { &self.package }

	/// The document whose scene this is.
	pub fn path(&self) -> &FwdPath { &self.path }

	/// The content id of the scene as it stands.
	pub fn cid(&self) -> &Cid { &self.cid }

	/// Whether every applied edit has been written, none waiting and none in
	/// flight, so the package's scene is this one.
	pub fn is_written(&self) -> bool { !self.unwritten && !self.writing }

	/// Why the package did not take the last edit, `None` once it takes one or
	/// this process claims the package.
	pub fn refusal(&self) -> Option<&EditRefusal> { self.refusal.as_ref() }

	/// Take the refusal held for the document open on `host`, where one is, onto
	/// that document unless it already says why an edit was not kept. The editor
	/// keeps each refusal on the open document's own host, which a reload
	/// replacing the editor despawns; held off every entity ([`RefusedEdits`]),
	/// it reaches the editor built again.
	pub fn adopt_refusal(world: &mut World, host: Entity) {
		let Some((package, path)) = world
			.get::<Self>(host)
			.map(|scene| (scene.package.clone(), scene.path.clone()))
		else {
			return;
		};
		let Some(refusal) = RefusedEdits::take(world, &package, &path) else {
			return;
		};
		let mut scene = world.get_mut::<Self>(host).unwrap();
		if scene.refusal.is_none() {
			scene.refusal = Some(refusal);
		}
	}

	/// [`open`](Self::open) the document `previous` held again, ie on the newer
	/// scene its last edit found: still saying why a refused edit is gone, and
	/// with a merged one to undo.
	///
	/// ## Errors
	/// Errors as [`open`](Self::open) does.
	pub fn reopen(
		world: &mut World,
		host: Entity,
		prefab: &InstancePrefab,
		previous: Self,
	) -> Result {
		Self::open(world, host, prefab)?;
		if previous.path != *prefab.path() {
			return OK;
		}
		world.get_mut::<Self>(host).unwrap().refusal = previous.refusal;
		if let Some(merged) = previous.merged
			&& merged.shown == *prefab.cid()
		{
			let types = SampleTypes::of(world);
			let mut history = EditHistory::new(merged.before.clone());
			history.record(
				&merged.before,
				prefab.body(),
				prefab.path().as_str(),
				&types,
			);
			world.entity_mut(host).insert(history);
		}
		OK
	}

	/// This process claimed the package, so what refused an edit has ended: each
	/// still says it was not kept, the one trace of it, until another is.
	#[cfg(all(feature = "compile", feature = "std"))]
	pub(crate) fn release_refusals(world: &mut World) {
		for mut scene in world.query::<&mut Self>().iter_mut(world) {
			if matches!(scene.refusal, Some(EditRefusal::Held(_))) {
				scene.refusal = Some(EditRefusal::Released);
			}
		}
		// the same for those held for an editor yet to be built
		if let Some(mut refused) = world.get_resource_mut::<RefusedEdits>() {
			for refusal in refused.0.values_mut() {
				if matches!(refusal, EditRefusal::Held(_)) {
					*refusal = EditRefusal::Released;
				}
			}
		}
	}

	/// Go back to the scene the package holds, every edit since dropped with
	/// its history, and keep `refusal` as the reason.
	///
	/// ## Errors
	/// Errors where the scene the package holds no longer applies.
	pub fn refuse(world: &mut World, host: Entity, refusal: PdsHeld) -> Result {
		let Some(mut scene) = world.get_mut::<Self>(host) else {
			return OK;
		};
		warn!("`{}` was not edited: {refusal}", scene.path);
		scene.refusal = Some(EditRefusal::Held(refusal));
		let (value, cid) = scene.kept.clone();
		if !scene.changed(&value) {
			return OK;
		}
		world
			.get_mut::<Record>(host)
			.ok_or_else(|| bevyhow!("entity {host} holds no scene document"))?
			.value = value.clone();
		Self::apply(world, host, value.clone(), false)?;
		let mut scene = world.get_mut::<Self>(host).unwrap();
		scene.unwritten = false;
		let applied = scene.cid.clone();
		Self::shown_as(world, host, &applied, cid);
		world
			.entity_mut(host)
			.insert(EditHistory::new(SceneBody::from_value(value)?));
		OK
	}

	/// Hold a write in flight that never lands: how a test stands in the
	/// window between an editor's writes.
	#[cfg(all(test, feature = "records"))]
	pub(crate) fn hold_write(world: &mut World, host: Entity) {
		world.get_mut::<Self>(host).unwrap().writing = true;
		PackageReloading::overtake(world);
	}

	/// Land every write of the scene, [held](Self::hold_write) or waiting.
	#[cfg(all(
		test,
		feature = "records",
		feature = "compile",
		feature = "bsx"
	))]
	pub(crate) fn land_write(world: &mut World, host: Entity) {
		let mut scene = world.get_mut::<Self>(host).unwrap();
		scene.writing = false;
		scene.unwritten = false;
	}

	/// The scene as it stands, every applied edit in it.
	///
	/// ## Errors
	/// Errors when the value is no scene body.
	pub fn body(&self) -> Result<SceneBody> {
		SceneBody::from_value(self.synced.clone())
	}

	/// Whether `next` differs from the scene as it stands.
	///
	/// Map equality ignores order, and for a scene order is meaning (the
	/// entities' order is child order), so a pure reorder counts as a change.
	fn changed(&self, next: &Value) -> bool {
		let keys = |scene: &Value| {
			SceneEntities::of(scene)
				.and_then(|entities| entities.keys())
				.ok()
		};
		self.synced != *next || keys(&self.synced) != keys(next)
	}

	/// Undo the last edit the document's [`EditHistory`] shows, where one
	/// is shown.
	///
	/// ## Errors
	/// Errors where `host` holds no history, or the scene before the edit is
	/// refused as any edit is.
	pub fn undo(world: &mut World, host: Entity) -> Result {
		Self::seek(world, host, EditHistory::undone)
	}

	/// Redo the edit after the one the document's [`EditHistory`] shows,
	/// where an undone edit waits.
	///
	/// ## Errors
	/// Errors as [`Self::undo`] does.
	pub fn redo(world: &mut World, host: Entity) -> Result {
		Self::seek(world, host, EditHistory::redone)
	}

	/// Show the instant of the history `to` names: the scene sampled there,
	/// applied as the document's next value, recording nothing.
	fn seek(
		world: &mut World,
		host: Entity,
		to: impl FnOnce(&EditHistory) -> Option<Duration>,
	) -> Result {
		let history = world
			.get::<EditHistory>(host)
			.ok_or_else(|| bevyhow!("entity {host} holds no edit history"))?;
		let Some(cursor) = to(history) else {
			return OK;
		};
		let next = history
			.sample(cursor, &SampleTypes::of(world))?
			.to_value()?;
		world
			.get_mut::<Record>(host)
			.ok_or_else(|| bevyhow!("entity {host} holds no scene document"))?
			.value = next.clone();
		Self::apply(world, host, next, false)?;
		world.get_mut::<EditHistory>(host).unwrap().seek(cursor);
		OK
	}

	/// Bring every live instance of the scene to `next`: plan every change against
	/// the scene as it stood, refusing the whole edit if any part is invalid,
	/// then apply it to each instance, hold the new scene and mark it unwritten,
	/// kept in its [`EditHistory`] where `record`, an edit and not a seek.
	fn apply(
		world: &mut World,
		host: Entity,
		next: Value,
		record: bool,
	) -> Result {
		let scene = world
			.get::<Self>(host)
			.ok_or_else(|| bevyhow!("entity {host} holds no scene document"))?;
		if !scene.changed(&next) {
			return OK;
		}
		let (package, path, synced) = (
			scene.package.clone(),
			scene.path.clone(),
			scene.synced.clone(),
		);
		let app_registry = world.resource::<AppTypeRegistry>().clone();
		let def_ids = world.resource::<DefIds>().clone();
		let planned = {
			let registry = app_registry.read();
			ScenePlan::new(&registry, &def_ids, &synced, &next).and_then(
				|plan| {
					let body = SceneBody::from_value(next.clone())?;
					let mut prefab = InstancePrefab::new(
						world,
						package.clone(),
						path.clone(),
						BlobRef::of(
							&MediaType::Postcard.serialize(&body)?,
							MediaType::Postcard,
						)
						.cid,
						Arc::new(body),
					)?;
					// an entity the edit kept keeps the place it was written
					if let Some(positions) = world
						.resource::<PrefabCache>()
						.get(&package, &path, &scene.cid)
						.and_then(|original| original.positions().cloned())
					{
						prefab = prefab.with_positions(positions);
					}
					(plan, prefab).xok()
				},
			)
		};
		let (plan, prefab) = match planned {
			Ok(planned) => planned,
			Err(err) => {
				// refuse the write: the document goes back to the scene as it
				// stood, so the two never disagree
				world.get_mut::<Record>(host).unwrap().value = synced;
				bevybail!("scene edit refused, document reverted: {err}");
			}
		};
		let prefab = world.resource_mut::<PrefabCache>().insert(prefab);
		// a document the located index holds follows the edit as its instances
		// do, so a seed validating against its fields reads them
		// at once
		if world
			.get_resource::<SchemaRegistry>()
			.is_some_and(|schemas| schemas.is_located(&path))
		{
			prefab.locate(&mut world.resource_mut::<SchemaRegistry>());
		}
		let uses = world
			.query::<(Entity, &Activation)>()
			.iter(world)
			.filter(|(_, activation)| activation.is_of(&package, &path))
			.map(|(site, _)| site)
			.collect::<Vec<_>>();
		let registry = app_registry.read();
		let mut resources_written = false;
		let mut written = HashSet::<Entity>::default();
		for site in uses {
			match plan.rebuilds_instances {
				true => {
					Activation::reload(world, site, prefab.clone())?;
				}
				false => {
					written.extend(plan.commit(
						world,
						site,
						&registry,
						&def_ids,
						&next,
						!resources_written,
					));
					resources_written = true;
					plan.rebuild_instances(world, site)?;
					if let Some(mut activation) =
						world.get_mut::<Activation>(site)
					{
						activation.cid = prefab.cid().clone();
					}
				}
			}
		}
		drop(registry);
		ReflectFieldRef::restore(world, &written);
		if record {
			let types = SampleTypes::of(world);
			let (before, after) =
				(SceneBody::from_value(synced)?, prefab.body().clone());
			if let Some(mut history) = world.get_mut::<EditHistory>(host) {
				history.record(&before, &after, path.as_str(), &types);
			}
		}
		let mut scene = world.get_mut::<Self>(host).unwrap();
		scene.synced = next;
		scene.cid = prefab.cid().clone();
		scene.unwritten = true;
		OK
	}
}

impl SceneDocument {
	/// Name the scene `edited` by `shown`, the content id its written patches
	/// give it ([`LinkedPackage::write_edit`]), where no edit has moved it
	/// since: the document, its prefab and each live instance showing it, so
	/// the reload its write signals finds them already showing it.
	fn shown_as(world: &mut World, host: Entity, edited: &Cid, shown: Cid) {
		let Some(scene) = world.get::<Self>(host) else {
			return;
		};
		if &scene.cid != edited || scene.unwritten {
			return;
		}
		let (package, path) = (scene.package.clone(), scene.path.clone());
		let held = world
			.get_resource::<PrefabCache>()
			.and_then(|cache| cache.get(&package, &path, edited));
		if let Some(prefab) = held {
			world
				.resource_mut::<PrefabCache>()
				.insert(prefab.shown_as(shown.clone()));
		}
		let mut activations = world.query::<&mut Activation>();
		for mut activation in activations.iter_mut(world).filter(|activation| {
			activation.is_of(&package, &path) && &activation.cid == edited
		}) {
			activation.cid = shown.clone();
		}
		world.get_mut::<Self>(host).unwrap().cid = shown;
	}
}

/// The system driving every changed scene document onto its live instances, in
/// the [`RecordSync`] chain after the field write-back, so an inspector's
/// edit lands in the world in the same pass it lands in the document.
pub(crate) fn sync_scene_documents(world: &mut World) -> Result {
	let changed = world
		.query_filtered::<(Entity, &Record, &SceneDocument), Changed<Record>>()
		.iter(world)
		// the revert of a refused edit is itself a change, already reflected
		.filter(|(_, document, scene)| scene.changed(&document.value))
		.map(|(host, document, _)| (host, document.value.clone()))
		.collect::<Vec<_>>();
	for (host, next) in changed {
		SceneDocument::apply(world, host, next, true)?;
	}
	OK
}

/// System: write each scene document holding an applied edit as the patches
/// it needs over its scene, into the package linked above it
/// ([`LinkedPackage::write_edit`]), one write in flight per document, so
/// a burst of keystrokes is a write or two and never one per key. Each write
/// is followed as a store change is ([`PackageWatchPlugin::changed_above`]),
/// so the package relinks and reads the patches, the instances already
/// showing them sitting the reload out, and a reload already reading lands
/// nothing and reads again.
#[cfg(feature = "records")]
pub(crate) fn write_scene_documents(world: &mut World) {
	let due = world
		.query::<(Entity, &SceneDocument)>()
		.iter(world)
		.filter(|(_, scene)| scene.unwritten && !scene.writing)
		.map(|(host, _)| host)
		.collect::<Vec<_>>();
	for host in due {
		let linked = world
			.with_state::<LinkedPackageQuery, _>(|packages| packages.get(host));
		let mut scene = world.get_mut::<SceneDocument>(host).unwrap();
		scene.unwritten = false;
		let body = scene.body();
		let path = scene.path.clone();
		// a dependency's document is its own package's to edit
		let linked =
			linked.and_then(|linked| match linked.key() == scene.package {
				true => linked.xok(),
				false => bevybail!(
					"`{path}` is a document of `{}`, a dependency of `{}`: edit it \
				 in its own package",
					scene.package,
					linked.key()
				),
			});
		let linked = match (linked, body) {
			(Ok(linked), Ok(body)) => (linked, body),
			(Err(err), _) | (_, Err(err)) => {
				world.handle_command_error::<SceneDocument>(err);
				continue;
			}
		};
		scene.writing = true;
		let edited = scene.cid.clone();
		let sent = scene.synced.clone();
		let package_key = scene.package.clone();
		let (base, seen) = scene.kept.clone();
		// a reload already reading may read what this replaces
		PackageReloading::overtake(world);
		let parsers = DocParsers::of(world);
		world.run_async_local(async move |world: AsyncWorld| -> Result {
			let written = match SceneBody::from_value(base) {
				Ok(base) => {
					linked
						.0
						.write_edit(&parsers, &path, (&base, &seen), &linked.1)
						.await
				}
				Err(err) => Err(err),
			};
			let shown = written.as_ref().ok().cloned();
			let refusal = written.as_ref().err().and_then(PdsHeld::of).cloned();
			let is_refused = refusal.is_some();
			// why the package did not keep the edit, held off every entity so
			// the editor built again after a reload still says so
			let package_refusal = refusal
				.as_ref()
				.map(|held| EditRefusal::Held(held.clone()))
				.or_else(|| {
					shown
						.as_ref()
						.filter(|written| !written.dropped.is_empty())
						.map(|written| {
							EditRefusal::Moved(written.dropped.clone())
						})
				});
			let refusal_path = path.clone();
			world
				.with(move |world: &mut World| -> Result {
					if let Some(mut scene) =
						world.get_mut::<SceneDocument>(host)
					{
						scene.writing = false;
						if let Some(written) = &shown {
							scene.refusal =
								(!written.dropped.is_empty()).then(|| {
									EditRefusal::Moved(written.dropped.clone())
								});
							match &written.merged_over {
								// a merged scene is opened by the reload below,
								// what is edited until then a change to what
								// was sent, its undo among them
								Some(before) => {
									scene.kept.0 = sent;
									scene.merged = Some(MergedEdit {
										before: before.clone(),
										shown: written.shown.clone(),
									});
								}
								None => {
									scene.kept = (sent, written.shown.clone());
								}
							}
						}
					}
					if let Some(WrittenEdit {
						shown,
						merged_over: None,
						..
					}) = shown
					{
						SceneDocument::shown_as(world, host, &edited, shown);
					}
					if let Some(refusal) = refusal {
						SceneDocument::refuse(world, host, refusal)?;
					}
					// relinked, so the package lists the patches
					if world.get_entity(host).is_ok() {
						PackageWatchPlugin::changed_above(world, host);
					}
					// held off every entity, which a reload replacing the editor
					// and the package's activation root does not lose, for the
					// editor built in their place to adopt
					match &package_refusal {
						Some(refusal) => RefusedEdits::record(
							world,
							package_key.clone(),
							refusal_path.clone(),
							refusal.clone(),
						),
						None => RefusedEdits::clear(
							world,
							&package_key,
							&refusal_path,
						),
					}
					OK
				})
				.await?;
			match is_refused {
				true => OK,
				false => written.map(|_| ()),
			}
		});
	}
}

/// Write every scene document holding an edit, answering whether each write
/// has ended.
#[cfg(all(feature = "records", feature = "std", not(target_arch = "wasm32")))]
pub(crate) fn scene_documents_written(world: &mut World) -> bool {
	write_scene_documents(world);
	world
		.query::<&SceneDocument>()
		.iter(world)
		.all(|scene| !scene.unwritten && !scene.writing)
}

/// Every change one edit asks of an instance, validated and deserialized before
/// anything is touched, so a refused edit leaves every instance exactly as it was.
pub(crate) struct ScenePlan {
	/// Whether the edit passes through a template invocation, which nothing
	/// patches through, so every instance reloads instead.
	rebuilds_instances: bool,
	/// The instances whose [`Instance`] changed, each rebuilt with its new
	/// entry rather than patched.
	instances: Vec<(EntityKey, Instance)>,
	/// The entities the planned values reference, by position.
	keys: EntityKeys,
	/// Entities the document dropped, whose subtrees despawn.
	removed: Vec<EntityKey>,
	/// Every entity the document holds, in document order.
	entities: Vec<EntityPlan>,
	/// Resource values to write.
	resources: Vec<Box<dyn PartialReflect>>,
	/// Resource keys to remove, each a def id or a held name.
	removed_resources: Vec<SmolStr>,
}

/// One entity's share of a [`ScenePlan`].
struct EntityPlan {
	key: EntityKey,
	/// Whether the document holds an owner for it (a `ChildOf`, or the
	/// `AttributeOf` of an attribute entity); without one it is a root and sits
	/// under the host.
	has_parent: bool,
	/// Component values to apply, in document order.
	apply: Vec<Box<dyn PartialReflect>>,
	/// Component keys to remove, each a def id or a held name.
	remove: Vec<SmolStr>,
}

/// A [`SceneDiff`] as a plan reads it: per entity, `None` the resources,
/// the components to write and those to remove, `ChildOf` among them where
/// an entity changed parent.
#[derive(Default)]
struct Changes {
	/// The components to write.
	apply: HashMap<Option<EntityKey>, HashSet<SmolStr>>,
	/// The components to remove.
	remove: HashMap<Option<EntityKey>, Vec<SmolStr>>,
	/// The entities only the next scene holds, every component written.
	added: HashSet<EntityKey>,
	/// The entities only the scene as it stood holds.
	removed_entities: Vec<EntityKey>,
}

impl Changes {
	fn of(diff: &SceneDiff) -> Self {
		let child_of = SmolStr::new(DefId::of::<ChildOf>().as_str());
		let mut changes = Self::default();
		for change in diff.changes() {
			match change {
				SceneChange::Inserted { entity, .. } => {
					changes.added.insert(entity.clone());
				}
				SceneChange::Removed { entity, .. } => {
					changes.removed_entities.push(entity.clone());
				}
				SceneChange::Moved {
					entity,
					parent: Some(Some(_)),
					..
				} => {
					changes.write(Some(entity.clone()), child_of.clone());
				}
				SceneChange::Moved {
					entity,
					parent: Some(None),
					..
				} => {
					changes
						.remove
						.entry(Some(entity.clone()))
						.or_default()
						.push(child_of.clone());
				}
				SceneChange::Moved { .. } => {}
				SceneChange::ComponentAdded { entity, key, .. }
				| SceneChange::ComponentChanged { entity, key, .. } => {
					changes.write(entity.clone(), key.clone());
				}
				SceneChange::ComponentRemoved { entity, key } => {
					changes
						.remove
						.entry(entity.clone())
						.or_default()
						.push(key.clone());
				}
			}
		}
		changes
	}

	fn write(&mut self, entity: Option<EntityKey>, key: SmolStr) {
		self.apply.entry(entity).or_default().insert(key);
	}

	/// Whether `entity`'s component `name` is written.
	fn applies(&self, entity: &Option<EntityKey>, name: &str) -> bool {
		entity
			.as_ref()
			.is_some_and(|entity| self.added.contains(entity))
			|| self
				.apply
				.get(entity)
				.is_some_and(|names| names.contains(name))
	}

	/// The components removed from `entity`.
	fn removed(&self, entity: &Option<EntityKey>) -> &[SmolStr] {
		self.remove
			.get(entity)
			.map(Vec::as_slice)
			.unwrap_or_default()
	}
}

impl ScenePlan {
	/// Diff `next` against `synced` ([`SceneDiff`]), deserializing every
	/// changed value.
	fn new(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		synced: &Value,
		next: &Value,
	) -> Result<Self> {
		let new = SceneEntities::of(next)?;
		// the whole-document check the walk cannot make: the world would only
		// discover a cycle by panicking
		new.assert_acyclic(registry, def_ids)?;
		let diff = SceneDiff::new(
			&SceneBody::from_value(synced.clone())?,
			&SceneBody::from_value(next.clone())?,
		);
		let changes = Changes::of(&diff);
		let instance = DefId::of::<Instance>();
		let keys = EntityKeys::new(new.keys()?);
		let mut references = Vec::new();
		let mut entities = Vec::new();
		let mut instances = Vec::new();
		let mut rebuilds_instances = false;
		// a builder has no component to patch: it ran when the instance was built
		let builds = |name: &str| -> Result<bool> {
			def_ids
				.resolve_key(registry, name)?
				.is_some_and(|registration| {
					registration.data::<ReflectComponent>().is_none()
				})
				.xok()
		};
		for key in new.keys()? {
			let components = new.components(&key).ok_or_else(|| {
				bevyhow!("entity #{key} is not a component map")
			})?;
			let entity = Some(key.clone());
			let mut plan = EntityPlan {
				key: key.clone(),
				has_parent: components
					.contains(DefId::of::<ChildOf>().as_str())
					|| components.contains(DefId::of::<AttributeOf>().as_str()),
				apply: Vec::new(),
				remove: changes.removed(&entity).to_vec(),
			};
			for (name, value) in components
				.iter()
				.filter(|(name, _)| changes.applies(&entity, name))
			{
				rebuilds_instances |= builds(name)?;
				let mut component =
					deserialize_typed(registry, def_ids, &keys, name, value)
						.map_err(|err| bevyhow!("entity #{key}: {err}"))?;
				// an instance already built is rebuilt with its new entry
				if name.as_str() == instance.as_str()
					&& !changes.added.contains(&key)
				{
					let instance = Instance::from_reflect(component.as_ref())
						.ok_or_else(|| {
						bevyhow!(
							"entity #{key}: an `Instance` that does not read"
						)
					})?;
					instances.push((key.clone(), instance));
					continue;
				}
				collect_references(
					registry,
					&keys,
					&mut component,
					&key,
					&mut references,
				);
				plan.apply.push(component);
			}
			for name in &plan.remove {
				rebuilds_instances |= builds(name)?;
			}
			entities.push(plan);
		}
		// a reference must name an entity the document holds: the world would
		// otherwise gain an entity the document does not describe
		for (source, target) in references {
			if !new.contains(&target) {
				bevybail!(
					"entity #{source} references #{target}, which the scene \
					does not hold"
				);
			}
		}
		let resources =
			Self::resources(registry, def_ids, &keys, next, &changes)?;
		let removed_resources = changes.removed(&None).to_vec();
		Self {
			rebuilds_instances,
			instances,
			keys,
			removed: changes.removed_entities,
			entities,
			resources,
			removed_resources,
		}
		.xok()
	}

	/// The resources `changes` writes, deserialized.
	fn resources(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		keys: &EntityKeys,
		next: &Value,
		changes: &Changes,
	) -> Result<Vec<Box<dyn PartialReflect>>> {
		let Some(resources) = next.get(SceneEntities::RESOURCES) else {
			return Ok(Vec::new());
		};
		resources
			.as_map()?
			.iter()
			.filter(|(name, _)| changes.applies(&None, name))
			.map(|(name, value)| {
				deserialize_typed(registry, def_ids, keys, name, value)
					.map_err(|err| bevyhow!("resource `{name}`: {err}"))
			})
			.collect()
	}

	/// Apply the plan to the instance at `site`, through its activation's key map,
	/// writing the resources where `write_resources` asks, once per edit
	/// whatever the instances, answering each entity a component was written
	/// to, whose bound fields [`ReflectFieldRef::restore`] then gives back
	/// their bindings' values. Infallible by construction: every lookup it
	/// needs was made while planning.
	fn commit(
		&self,
		world: &mut World,
		site: Entity,
		registry: &TypeRegistry,
		def_ids: &DefIds,
		next: &Value,
		write_resources: bool,
	) -> HashSet<Entity> {
		let mut written = HashSet::default();
		let Some((root, mut entity_map)) = Self::built(world, site) else {
			return written;
		};
		// removed entities despawn with their subtrees, which the plan proved
		// the document no longer references
		for key in &self.removed {
			if let Some(entity) = entity_map.remove(key)
				&& let Ok(entity) = world.get_entity_mut(entity)
			{
				entity.despawn();
			}
		}
		// every entity the document holds is live before any reference to it is
		// applied, so a forward reference resolves to the real entity
		for plan in &self.entities {
			let mapped = entity_map
				.world(&plan.key)
				.filter(|entity| world.entities().contains(*entity));
			if mapped.is_none() {
				let entity = world.spawn_empty().id();
				entity_map.insert(&plan.key, entity);
			}
		}
		let mut mapper = KeyMapper {
			keys: &self.keys,
			entity_map: &entity_map,
		};
		for plan in &self.entities {
			let entity = entity_map.world(&plan.key).unwrap();
			if !plan.apply.is_empty() {
				written.insert(entity);
			}
			for component in &plan.apply {
				apply_value(
					world,
					entity,
					component.as_ref(),
					&mut mapper,
					registry,
				)
				.expect("planned against this registry");
			}
			for name in &plan.remove {
				match reflect_component(registry, def_ids, name) {
					Some(reflect) => {
						reflect.remove(&mut world.entity_mut(entity));
					}
					// a component the load held, dropped from where it is held
					None => Unregistered::remove_from(
						&mut world.entity_mut(entity),
						name,
					),
				}
			}
			// an entity owned by nothing sits under the instance's root, which the
			// scene's own root is
			if !plan.has_parent
				&& entity != root
				&& world.get::<ChildOf>(entity).map(ChildOf::parent)
					!= Some(root)
			{
				world.entity_mut(entity).insert(ChildOf(root));
			}
		}
		if write_resources {
			for resource in &self.resources {
				write_resource(world, resource.as_ref(), &mut mapper, registry)
					.expect("planned against this registry");
			}
			for name in &self.removed_resources {
				remove_resource(world, registry, def_ids, name);
			}
		}
		// the document's entity order is child order: each parent's `Children`
		// follow it, so a reparent lands where the document says and a reboot
		// from the store reproduces the live order
		let entities = SceneEntities::of(next).expect("planned");
		let child_of = DefId::of::<ChildOf>();
		let mut children_of = HashMap::<EntityKey, Vec<Entity>>::default();
		for key in entities.keys().expect("planned") {
			if let Some(parent) = entities.target(&key, &child_of) {
				children_of
					.entry(parent)
					.or_default()
					.push(entity_map.world(&key).unwrap());
			}
		}
		for (parent, ordered) in children_of {
			order_children(world, entity_map.world(&parent).unwrap(), &ordered);
		}
		Self::set_keys(world, site, entity_map);
		written
	}

	/// The root and key map of the scene built at `site`, an activation's
	/// or a live page's, whose root is its site.
	pub(crate) fn built(
		world: &World,
		site: Entity,
	) -> Option<(Entity, TemplateEntityMap)> {
		let site_ref = world.get_entity(site).ok()?;
		if let Some(activation) = site_ref.get::<Activation>() {
			return Some((activation.root, activation.keys.clone()));
		}
		site_ref
			.get::<TransientScene>()
			.map(|scene| (site, scene.keys.clone()))
	}

	/// Record `keys` as the key map of the scene built at `site`.
	fn set_keys(world: &mut World, site: Entity, keys: TemplateEntityMap) {
		if let Some(mut activation) = world.get_mut::<Activation>(site) {
			activation.keys = keys;
		} else if let Some(mut scene) = world.get_mut::<TransientScene>(site) {
			scene.keys = keys;
		}
	}

	/// Bring the scene built at `site`, an activation or a live page, from
	/// `from` to what `to` holds in place, as an edit reaches each instance
	/// of its document: a plain component applied by key, a removed entity
	/// despawned, an instance whose entry changed rebuilt. A change passing
	/// through a template reloads an activation whole, and is refused for a
	/// page, which only its next request builds again.
	///
	/// ## Errors
	/// Errors when `to` does not plan against `from`, and when a reload
	/// does not build.
	pub(crate) fn show(
		world: &mut World,
		site: Entity,
		from: &SceneBody,
		to: &Arc<InstancePrefab>,
	) -> Result {
		let (from, next) = (from.to_value()?, to.body().to_value()?);
		let app_registry = world.resource::<AppTypeRegistry>().clone();
		let def_ids = world.resource::<DefIds>().clone();
		let plan = {
			let registry = app_registry.read();
			Self::new(&registry, &def_ids, &from, &next)?
		};
		match (plan.rebuilds_instances, world.get::<Activation>(site)) {
			(true, Some(_)) => {
				Activation::reload(world, site, to.clone())?;
			}
			(true, None) => bevybail!(
				"`{}` changes through a template, which a page only builds \
				 again on its next request",
				to.path()
			),
			(false, _) => {
				let registry = app_registry.read();
				let written =
					plan.commit(world, site, &registry, &def_ids, &next, true);
				drop(registry);
				ReflectFieldRef::restore(world, &written);
				plan.rebuild_instances(world, site)?;
			}
		}
		OK
	}

	/// Rebuild each instance within the instance at `site` whose [`Instance`] the edit
	/// changed, with its new entry: its props and the document it names, where
	/// that document's scene is held, else the instance at `site` reloads whole,
	/// the instance within loading its scene as it builds.
	fn rebuild_instances(&self, world: &mut World, site: Entity) -> Result {
		for (key, instance) in &self.instances {
			let Some(nested) =
				Self::built(world, site).and_then(|(_, keys)| keys.world(key))
			else {
				continue;
			};
			let held = world
				.with_state::<LinkedPackageQuery, _>(|packages| {
					packages.get(nested)
				})
				.and_then(|linked| linked.held(world, &instance.document))?;
			match (held, world.get_mut::<Activation>(nested)) {
				(Some(prefab), Some(mut activation)) => {
					activation.instance = instance.clone();
					// the props passed whole, completed again as it reloads
					activation.defaulted.clear();
					world.entity_mut(nested).insert(Props(
						instance.props.clone().unwrap_or_default(),
					));
					Activation::reload(world, nested, prefab)?;
				}
				_ => {
					let Some(activation) = world.get::<Activation>(site) else {
						continue;
					};
					let prefab = world
						.resource::<PrefabCache>()
						.get(
							&activation.package,
							&activation.path,
							&activation.cid,
						)
						.ok_or_else(|| {
							bevyhow!("`{}` is not held", activation.path)
						})?;
					Activation::reload(world, site, prefab)?;
					return Ok(());
				}
			}
		}
		Ok(())
	}
}

/// Put the document's children of `parent` in `ordered` order, leaving any
/// child the document does not describe (editor ui, a form's rows)
/// exactly where it sits.
fn order_children(world: &mut World, parent: Entity, ordered: &[Entity]) {
	let children = world
		.get::<Children>(parent)
		.map(|children| children.iter().collect::<Vec<_>>())
		.unwrap_or_default();
	// the described children still under this parent, and the slots they
	// occupy, refilled in document order
	let present = ordered
		.iter()
		.filter(|child| children.contains(child))
		.copied()
		.collect::<HashSet<_>>();
	let slots = children
		.iter()
		.enumerate()
		.filter(|(_, child)| present.contains(*child))
		.map(|(slot, _)| slot);
	let reordered = slots
		.zip(ordered.iter().filter(|child| present.contains(*child)))
		.fold(children.clone(), |mut children, (slot, child)| {
			children[slot] = *child;
			children
		});
	if reordered != children {
		world.entity_mut(parent).replace_children(&reordered);
	}
}

/// Maps the in-template entity a planned value holds in place of a key (see
/// [`EntityKeys`]) to the live entity the document's [`TemplateEntityMap`]
/// holds for that key. Every key was proved present and made live before this
/// runs.
struct KeyMapper<'a> {
	keys: &'a EntityKeys,
	entity_map: &'a TemplateEntityMap,
}

impl EntityMapper for KeyMapper<'_> {
	fn get_mapped(&mut self, source: Entity) -> Entity {
		if source == Entity::PLACEHOLDER {
			return Entity::PLACEHOLDER;
		}
		self.keys
			.key(source)
			.and_then(|key| self.entity_map.world(key))
			.unwrap_or(Entity::PLACEHOLDER)
	}
	fn set_mapped(&mut self, _source: Entity, _target: Entity) {}
}

/// Records every entity a component references, mapping nothing.
struct ReferenceCollector<'a> {
	keys: &'a EntityKeys,
	source: &'a EntityKey,
	references: &'a mut Vec<(EntityKey, EntityKey)>,
}

impl EntityMapper for ReferenceCollector<'_> {
	fn get_mapped(&mut self, entity: Entity) -> Entity {
		// a placeholder names no entity
		if entity != Entity::PLACEHOLDER
			&& let Some(target) = self.keys.key(entity)
		{
			self.references.push((self.source.clone(), target));
		}
		entity
	}
	fn set_mapped(&mut self, _source: Entity, _target: Entity) {}
}

/// Every `(referrer, target)` file-key pair `component` holds, via the
/// registered `map_entities`, so a dangling reference is caught before the
/// world sees it. The collector maps every entity to itself, so the component
/// is unchanged by the walk.
fn collect_references(
	registry: &TypeRegistry,
	keys: &EntityKeys,
	component: &mut Box<dyn PartialReflect>,
	source: &EntityKey,
	references: &mut Vec<(EntityKey, EntityKey)>,
) {
	let Some(reflect) = component
		.get_represented_type_info()
		.and_then(|info| registry.get(info.type_id()))
		.and_then(|registration| registration.data::<ReflectComponent>())
	else {
		return;
	};
	// a concrete value (the typed reader converts through `FromReflect`) is
	// `Reflect`; a dynamic that failed to convert holds no mappable entity
	if let Some(concrete) = component.try_as_reflect_mut() {
		reflect.map_entities(concrete, &mut ReferenceCollector {
			keys,
			source,
			references,
		});
	}
}

/// Read a component or resource value as the registered type `name` names,
/// its references as the in-template entities of `keys`.
fn deserialize_typed(
	registry: &TypeRegistry,
	def_ids: &DefIds,
	keys: &EntityKeys,
	name: &str,
	value: &Value,
) -> Result<Box<dyn PartialReflect>> {
	let registration = def_ids
		.resolve_key(registry, name)?
		.ok_or_else(|| bevyhow!("`{name}` is not a registered type"))?;
	keys.deserialize(registration, registry, value)
}

/// The reflected component `name` names, if any: the plan resolved every key
/// against this registry, so none errors here.
fn reflect_component<'a>(
	registry: &'a TypeRegistry,
	def_ids: &DefIds,
	name: &str,
) -> Option<&'a ReflectComponent> {
	def_ids
		.resolve_key(registry, name)
		.ok()
		.flatten()?
		.data::<ReflectComponent>()
}

/// Remove the resource `name` names from the world, if present.
fn remove_resource(
	world: &mut World,
	registry: &TypeRegistry,
	def_ids: &DefIds,
	name: &str,
) {
	let Some(reflect) = reflect_component(registry, def_ids, name) else {
		return;
	};
	let id = reflect.register_component(world);
	if let Some(entity) = world.resource_entities().get(id) {
		reflect.remove(&mut world.entity_mut(entity));
	}
}

#[cfg(all(test, feature = "compile", feature = "bsx"))]
mod test {
	use crate::instance::instance::test::outline;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A component with runtime state beside it, so an untouched entity proves
	/// the apply is in place.
	#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Health(u32);

	/// Runtime-only state: unregistered, so never in a scene.
	#[derive(Component)]
	struct Ticks(u32);

	#[derive(Debug, Default, Clone, PartialEq, Resource, Reflect)]
	#[reflect(Resource, Default)]
	struct DocumentScore(u32);

	/// A template invocation a scene holds, its output named by `label`.
	#[template]
	fn Badge(label: String) -> impl Bundle { Name::new(label) }

	const HEALTH: DefId = def_id!("org.beet.scene#health");
	const SCORE: &str = "org.beet.scene#documentScore";
	const CHILD_OF: DefId = def_id!("org.beet.vnd.bevyecs#childOf");
	const INSTANCE: DefId = def_id!("org.beet.core#instance");

	/// `section` holding `a` (Health 1) and `b` (Health 2).
	const CARD: &str = "<section><a {Health(1)}/><b {Health(2)}/></section>";
	/// The keys of [`CARD`]'s entities, their places in the markup.
	const SECTION: &str = "0";
	const A: &str = "0/a.0";
	const B: &str = "0/b.0";
	/// An entity an edit adds.
	const C: &str = "0/c.0";

	fn key(text: &str) -> EntityKey { EntityKey::parse(text).unwrap() }

	/// A world of `documents`, `main.bsx` built onto a root, with the test
	/// types registered.
	async fn load(documents: &[(&str, &str)]) -> (World, BlobStore, Entity) {
		load_in(BlobStore::temp(), documents).await
	}

	/// [`load`] with the package in `store`.
	async fn load_in(
		store: BlobStore,
		documents: &[(&str, &str)],
	) -> (World, BlobStore, Entity) {
		let mut app = App::new();
		app.add_plugins((AsyncPlugin, RecordPlugin, SceneStorePlugin))
			.register_type::<Health>()
			.register_type::<DocumentScore>()
			.register_type::<Name>()
			.install_types::<Badge>();
		let mut world = core::mem::take(app.world_mut());
		for (path, text) in documents {
			store
				.insert(&FwdPath::new(*path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let root = world.spawn_empty().id();
		let source = store.clone();
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::compile(
					&world,
					&source,
					&fwd_path!("main.bsx"),
					BlobCache::new(BlobStore::temp()),
				)
				.await?
				.build_entry(&world, root)
				.await
			})
			.await
			.unwrap();
		AsyncRunner::settle_async_tasks(&mut world).await;
		(world, store, root)
	}

	/// Two instances of [`CARD`].
	async fn two_cards() -> (World, BlobStore, Entity) {
		load(&TWO_CARDS).await
	}

	const TWO_CARDS: [(&str, &str); 2] = [
		("Card.bsx", CARD),
		(
			"main.bsx",
			r#"<main><Instance document="./Card"/><Instance document="./Card"/></main>"#,
		),
	];

	/// Open the scene of `path` on a host under `root`, as the editor does.
	fn open(world: &mut World, root: Entity, path: &str) -> Entity {
		let activation = world
			.query_once::<&Activation>()
			.into_iter()
			.find(|activation| activation.path.as_str() == path)
			.unwrap();
		let prefab = world
			.resource::<PrefabCache>()
			.get(&activation.package, &activation.path, &activation.cid)
			.unwrap();
		let host = world.spawn(ChildOf(root)).id();
		SceneDocument::open(world, host, &prefab).unwrap();
		host
	}

	/// The scene the package linked on `root` holds at `path`.
	fn held(
		world: &mut World,
		root: Entity,
		path: &str,
	) -> alloc::sync::Arc<InstancePrefab> {
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		linked
			.held(world, &DocPath::from(FwdPath::new(path).unwrap()))
			.unwrap()
			.unwrap()
	}

	/// The instances of `path`, in tree order.
	fn instances(world: &mut World, path: &str) -> Vec<Entity> {
		world
			.query::<(Entity, &Activation)>()
			.iter(world)
			.filter(|(_, activation)| activation.path.as_str() == path)
			.map(|(site, _)| site)
			.collect()
	}

	/// The live entity at `key` in the instance at `site`.
	fn entity(world: &World, site: Entity, key_path: &str) -> Entity {
		world
			.get::<Activation>(site)
			.unwrap()
			.keys
			.world(&key(key_path))
			.unwrap()
	}

	/// Edit the scene document as an inspector would, through `RecordQuery`,
	/// then run one sync pass.
	fn edit(
		world: &mut World,
		host: Entity,
		func: impl FnOnce(&mut Value) + Send + Sync + 'static,
	) -> Result {
		world
			.run_system_once_with(
				|In((host, func)): In<(
					Entity,
					Box<dyn FnOnce(&mut Value) + Send + Sync>,
				)>,
				 mut query: RecordQuery| {
					let field = FieldRef::new(FieldPath::default())
						.with_record(RecordPath::This);
					query
						.with_field(host, &field, |value| func(value))
						.unwrap();
				},
				(host, Box::new(func) as Box<_>),
			)
			.unwrap();
		world
			.run_system_once(crate::body::sync_scene_documents)
			.unwrap()
	}

	/// Entity count per archetype, each named by its sorted component names,
	/// so two worlds holding the same shapes compare equal.
	fn archetypes(world: &World) -> Vec<(Vec<String>, u32)> {
		let mut archetypes = world
			.archetypes()
			.iter()
			.filter(|archetype| !archetype.is_empty())
			.map(|archetype| {
				let mut names = archetype
					.components()
					.iter()
					.filter_map(|id| world.components().get_info(*id))
					.map(|info| info.name().to_string())
					.collect::<Vec<_>>();
				names.sort();
				(names, archetype.len())
			})
			.collect::<Vec<_>>();
		archetypes.sort();
		archetypes
	}

	fn entities(scene: &mut Value) -> SceneEntitiesMut<'_> {
		SceneEntities::of_mut(scene).unwrap()
	}

	/// A value edit lands on every live instance in place: the same entities, their
	/// runtime state kept, each instance recording the edited scene.
	#[beet_core::test]
	async fn an_edit_changes_every_live_instance_in_place() {
		let (mut world, _, root) = two_cards().await;
		let host = open(&mut world, root, "Card.bsx");
		let sites = instances(&mut world, "Card.bsx");
		sites.len().xpect_eq(2);
		let before = sites
			.iter()
			.map(|site| (entity(&world, *site, A), entity(&world, *site, B)))
			.collect::<Vec<_>>();
		for (a, _) in &before {
			world.entity_mut(*a).insert(Ticks(7));
		}
		let original = world.get::<SceneDocument>(host).unwrap().cid().clone();
		edit(&mut world, host, |scene| {
			entities(scene)
				.insert_component(key(B), &HEALTH, 9u64)
				.unwrap();
		})
		.unwrap();
		let edited = world.get::<SceneDocument>(host).unwrap().cid().clone();
		edited.xpect_not_eq(original);
		for (site, (a, b)) in sites.iter().zip(before) {
			world.get::<Health>(b).unwrap().xpect_eq(Health(9));
			world.get::<Health>(a).unwrap().xpect_eq(Health(1));
			world.get::<Ticks>(a).unwrap().0.xpect_eq(7);
			entity(&world, *site, B).xpect_eq(b);
			world
				.get::<Activation>(*site)
				.unwrap()
				.cid
				.xpect_eq(edited.clone());
		}
	}

	/// An added component inserts, a removed one removes, an added entity
	/// spawns under each instance's root, a removed one despawns, and a reparent
	/// follows the document's order.
	#[beet_core::test]
	async fn the_document_shapes_every_use() {
		let (mut world, _, root) = two_cards().await;
		let host = open(&mut world, root, "Card.bsx");
		edit(&mut world, host, |scene| {
			let mut entities = entities(scene);
			entities.remove_component(key(A), &HEALTH).unwrap();
			entities
				.insert_component(key(A), &DefId::of::<Name>(), "first")
				.unwrap();
			entities.remove_entity(key(B));
			entities.insert_entity(
				key(C),
				Map::new([(CHILD_OF.as_str(), key(SECTION).reference())]),
			);
		})
		.unwrap();
		for site in instances(&mut world, "Card.bsx") {
			let (section, a) =
				(entity(&world, site, SECTION), entity(&world, site, A));
			world.get::<Health>(a).xpect_none();
			world.get::<Name>(a).unwrap().as_str().xpect_eq("first");
			world
				.get::<Activation>(site)
				.unwrap()
				.keys
				.world(&key(B))
				.xpect_none();
			world.get::<Children>(section).unwrap().len().xpect_eq(2);
		}
	}

	/// A write that would leave the scene invalid is refused whole and the
	/// document reverted, no instance touched.
	#[beet_core::test]
	async fn an_invalid_edit_is_refused_and_reverted() {
		let (mut world, _, root) = two_cards().await;
		let host = open(&mut world, root, "Card.bsx");
		let before = world.get::<Record>(host).unwrap().value.clone();
		edit(&mut world, host, |scene| {
			let mut entities = entities(scene);
			entities.insert_component(key(B), &HEALTH, 9u64).unwrap();
			entities
				.insert_component(key(A), &CHILD_OF, key("0/z.0").reference())
				.unwrap();
		})
		.unwrap_err()
		.to_string()
		.xpect_contains("refused");
		world
			.get::<Record>(host)
			.unwrap()
			.value
			.clone()
			.xpect_eq(before);
		for site in instances(&mut world, "Card.bsx") {
			world
				.get::<Health>(entity(&world, site, B))
				.unwrap()
				.xpect_eq(Health(2));
		}
	}

	/// A resource the scene holds is written once whatever the instances.
	#[beet_core::test]
	async fn a_resource_is_written_once() {
		let (mut world, _, root) = two_cards().await;
		let host = open(&mut world, root, "Card.bsx");
		edit(&mut world, host, |scene| {
			scene.as_map_mut().unwrap().insert(
				SceneEntities::RESOURCES,
				Value::Map(Map::new([(SCORE, Value::from(3u64))])),
			);
		})
		.unwrap();
		world
			.resource::<DocumentScore>()
			.clone()
			.xpect_eq(DocumentScore(3));
	}

	/// An edit applied by plan leaves the world as a reload of the edited
	/// scene does, the state a reload drops aside.
	#[beet_core::test]
	async fn an_edit_by_plan_matches_a_reload() {
		let (mut world, _, root) = two_cards().await;
		let host = open(&mut world, root, "Card.bsx");
		edit(&mut world, host, |scene| {
			let mut entities = entities(scene);
			entities.insert_component(key(B), &HEALTH, 9u64).unwrap();
			entities.insert_entity(
				key(C),
				Map::new([(CHILD_OF.as_str(), key(SECTION).reference())]),
			);
		})
		.unwrap();
		let planned = archetypes(&world);
		let scene = world.get::<SceneDocument>(host).unwrap();
		let (package, cid) = (scene.package().clone(), scene.cid().clone());
		let prefab = world
			.resource::<PrefabCache>()
			.get(&package, &fwd_path!("Card.bsx"), &cid)
			.unwrap();
		for site in instances(&mut world, "Card.bsx") {
			Activation::reload(&mut world, site, prefab.clone()).unwrap();
		}
		world.flush();
		archetypes(&world).xpect_eq(planned);
	}

	/// An edit to a template invocation reloads the document's instances, since
	/// nothing patches through a builder.
	#[beet_core::test]
	async fn a_builder_edit_reloads_the_instances() {
		let (mut world, _, root) = load(&[
			("Card.bsx", r#"<section><Badge label="one"/></section>"#),
			("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
		])
		.await;
		let host = open(&mut world, root, "Card.bsx");
		let site = instances(&mut world, "Card.bsx")[0];
		let built = world.get::<Activation>(site).unwrap().root;
		let badge =
			SceneEntities::of(&world.get::<Record>(host).unwrap().value)
				.unwrap()
				.keys()
				.unwrap()
				.into_iter()
				.find(|key| {
					SceneEntities::of(&world.get::<Record>(host).unwrap().value)
						.unwrap()
						.components(key)
						.is_some_and(|components| {
							components
								.0
								.keys()
								.any(|name| name.ends_with("#badge"))
						})
				})
				.unwrap();
		let badge_path =
			SceneEntities::of(&world.get::<Record>(host).unwrap().value)
				.unwrap()
				.components(&badge)
				.unwrap()
				.0
				.keys()
				.find(|name| name.ends_with("#badge"))
				.map(|name| DefId::parse(name).unwrap())
				.unwrap();
		edit(&mut world, host, move |scene| {
			entities(scene)
				.insert_component(
					badge,
					&badge_path,
					value!({ "label": "two" }),
				)
				.unwrap();
		})
		.unwrap();
		world
			.get::<Activation>(site)
			.unwrap()
			.root
			.xpect_not_eq(built);
		world
			.query_once::<&Name>()
			.into_iter()
			.any(|name| name.as_str() == "two")
			.xpect_true();
	}

	/// An instance within the open scene is one node: editing its props rebuilds
	/// it within each instance of the scene, the rest of the scene in place.
	#[beet_core::test]
	async fn an_instance_edit_rebuilds_that_use() {
		let (mut world, _, root) = load(&[
			(
				"Card.bsx",
				r#"<StringField name="title"/><h2>{$prop:title}</h2>"#,
			),
			(
				"Pair.bsx",
				r#"<section><Instance document="./Card" props={title:"one"}/></section>"#,
			),
			("main.bsx", r#"<main><Instance document="./Pair"/></main>"#),
		])
		.await;
		AsyncRunner::settle_async_tasks(&mut world).await;
		world.update_local();
		outline(&world, root)
			.xpect_eq("<main><section><h2>one</h2></section></main>");
		let host = open(&mut world, root, "Pair.bsx");
		let pair = instances(&mut world, "Pair.bsx")[0];
		let section = entity(&world, pair, SECTION);
		let card = instances(&mut world, "Card.bsx")[0];
		let card_root = world.get::<Activation>(card).unwrap().root;
		edit(&mut world, host, |scene| {
			let entities = SceneEntities::of(scene).unwrap();
			let key = entities
				.keys()
				.unwrap()
				.into_iter()
				.find(|key| {
					entities.components(key).is_some_and(|components| {
						components.contains(INSTANCE.as_str())
					})
				})
				.unwrap();
			SceneEntities::of_mut(scene)
				.unwrap()
				.component_mut(key, &INSTANCE)
				.unwrap()
				.as_map_mut()
				.unwrap()
				.insert("props", value!({ "title": "two" }));
		})
		.unwrap();
		AsyncRunner::settle_async_tasks(&mut world).await;
		world.update_local();
		outline(&world, root)
			.xpect_eq("<main><section><h2>two</h2></section></main>");
		entity(&world, pair, SECTION).xpect_eq(section);
		world
			.get::<Activation>(card)
			.unwrap()
			.root
			.xpect_not_eq(card_root);
	}

	/// Each edit is one step of the document's history: undone in reverse
	/// order and redone in order on every instance, a seek recording nothing.
	#[beet_core::test]
	async fn an_edit_is_undone_and_redone_in_every_instance() {
		let (mut world, _, root) = two_cards().await;
		let host = open(&mut world, root, "Card.bsx");
		let added = ScenePatch::insert_key(&key(SECTION));
		edit(&mut world, host, |scene| {
			entities(scene)
				.insert_component(key(B), &HEALTH, 9u64)
				.unwrap();
		})
		.unwrap();
		let added_key = added.clone();
		edit(&mut world, host, move |scene| {
			entities(scene).insert_entity(
				&added_key,
				Map::new([(CHILD_OF.as_str(), key(SECTION).reference())]),
			);
		})
		.unwrap();
		let shown = |world: &mut World| {
			instances(world, "Card.bsx")
				.into_iter()
				.map(|site| {
					let health =
						world.get::<Health>(entity(world, site, B)).unwrap().0;
					let added = world
						.get::<Activation>(site)
						.unwrap()
						.keys
						.world(&added)
						.is_some();
					(health, added)
				})
				.collect::<Vec<_>>()
		};
		shown(&mut world).xpect_eq(vec![(9, true); 2]);
		SceneDocument::undo(&mut world, host).unwrap();
		shown(&mut world).xpect_eq(vec![(9, false); 2]);
		SceneDocument::undo(&mut world, host).unwrap();
		shown(&mut world).xpect_eq(vec![(2, false); 2]);
		// the document shows what the instances do, and a seek kept both edits
		SceneEntities::of(&world.get::<Record>(host).unwrap().value)
			.unwrap()
			.contains(&added)
			.xpect_false();
		let history = world.get::<EditHistory>(host).unwrap();
		history.can_undo().xpect_false();
		history.timeline().edits().len().xpect_eq(2);
		SceneDocument::redo(&mut world, host).unwrap();
		SceneDocument::redo(&mut world, host).unwrap();
		shown(&mut world).xpect_eq(vec![(9, true); 2]);
		world
			.get::<EditHistory>(host)
			.unwrap()
			.can_redo()
			.xpect_false();
	}

	/// An undo back to where the editor opened writes the patches it found,
	/// none, so the package shows its scene as compiled again.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn an_undo_to_the_start_writes_what_the_session_found() {
		let (mut world, _, root) = two_cards().await;
		let host = open(&mut world, root, "Card.bsx");
		let compiled = |world: &World| {
			world
				.get::<LinkedPackage>(root)
				.unwrap()
				.package()
				.scene(&DocPath::from(fwd_path!("Card.bsx")))
				.unwrap()
				.1
		};
		let found = compiled(&world);
		edit(&mut world, host, |scene| {
			entities(scene)
				.insert_component(key(B), &HEALTH, 9u64)
				.unwrap();
		})
		.unwrap();
		let settle = async |world: &mut World| {
			for _ in 0..8 {
				world.update_local();
				AsyncRunner::settle_async_tasks(world).await;
			}
		};
		settle(&mut world).await;
		compiled(&world).xpect_not_eq(found.clone());
		SceneDocument::undo(&mut world, host).unwrap();
		settle(&mut world).await;
		compiled(&world).xpect_eq(found);
	}

	/// An edit another process's hold on the package refuses goes back to the
	/// last one kept, in every instance, saying why, and one made once that
	/// process ends is kept.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test(timeout_ms = 20_000)]
	async fn an_edit_beside_a_server_goes_back() {
		let dir = TempDir::new().unwrap();
		let store = BlobStore::new(FsStore::new(dir.path().clone()));
		let (mut world, _, root) = load_in(store, &TWO_CARDS).await;
		let host = open(&mut world, root, "Card.bsx");
		let set = async |world: &mut World, health: u64| {
			edit(world, host, move |scene| {
				entities(scene)
					.insert_component(key(B), &HEALTH, health)
					.unwrap();
			})
			.unwrap();
			for _ in 0..8 {
				world.update_local();
				AsyncRunner::settle_async_tasks(world).await;
			}
			instances(world, "Card.bsx")
				.into_iter()
				.map(|site| {
					world.get::<Health>(entity(world, site, B)).unwrap().0
				})
				.collect::<Vec<_>>()
		};
		set(&mut world, 5).await.xpect_eq(vec![5, 5]);
		let kept = world.get::<SceneDocument>(host).unwrap().cid().clone();

		let server = held_elsewhere(dir.path().join(".beet/pds.serving"));
		set(&mut world, 9).await.xpect_eq(vec![5, 5]);
		let scene = world.get::<SceneDocument>(host).unwrap();
		scene
			.refusal()
			.unwrap()
			.to_string()
			.xpect_contains("another process (pid 7)");
		scene.is_written().xpect_true();
		scene.cid().xpect_eq(kept);
		world
			.get::<EditHistory>(host)
			.unwrap()
			.can_undo()
			.xpect_false();

		server.unlock().unwrap();
		set(&mut world, 9).await.xpect_eq(vec![9, 9]);
		world
			.get::<SceneDocument>(host)
			.unwrap()
			.refusal()
			.xpect_none();
	}

	/// Why an edit was not kept waits for the editor opened next, as that
	/// process ends meanwhile, and is gone once an edit is kept.
	#[cfg(all(
		feature = "compile",
		feature = "std",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	async fn a_refusal_waits_for_the_next_editor() {
		let dir = TempDir::new().unwrap();
		let store = BlobStore::new(FsStore::new(dir.path().clone()));
		let (mut world, _, root) = load_in(store, &TWO_CARDS).await;
		let set = async |world: &mut World, host: Entity, health: u64| {
			edit(world, host, move |scene| {
				entities(scene)
					.insert_component(key(B), &HEALTH, health)
					.unwrap();
			})
			.unwrap();
			for _ in 0..8 {
				world.update_local();
				AsyncRunner::settle_async_tasks(world).await;
			}
		};
		let next = |world: &mut World| {
			let host = open(world, root, "Card.bsx");
			SceneDocument::adopt_refusal(world, host);
			let refusal = world
				.get::<SceneDocument>(host)
				.unwrap()
				.refusal()
				.map(ToString::to_string);
			(host, refusal)
		};
		let host = open(&mut world, root, "Card.bsx");
		let server = held_elsewhere(dir.path().join(".beet/pds.serving"));
		set(&mut world, host, 9).await;
		server.unlock().unwrap();
		set(&mut world, host, 5).await;
		next(&mut world).1.xpect_none();

		server.try_lock().unwrap();
		set(&mut world, host, 9).await;
		world.entity_mut(host).despawn();
		server.unlock().unwrap();
		SceneDocument::release_refusals(&mut world);
		next(&mut world)
			.1
			.unwrap()
			.xpect_contains("has ended since, so make it again");
	}

	/// A document opened again keeps why its own edit was refused, another
	/// document opened in its place says nothing of it.
	#[beet_core::test]
	async fn a_document_opened_again_keeps_its_refusal() {
		let (mut world, _, root) = two_cards().await;
		let host = open(&mut world, root, "Card.bsx");
		let refusal = EditRefusal::Moved(vec!["a change".into()]);
		world.get_mut::<SceneDocument>(host).unwrap().refusal =
			Some(refusal.clone());
		for (path, expected) in
			[("Card.bsx", Some(refusal)), ("main.bsx", None)]
		{
			let previous =
				world.entity_mut(host).take::<SceneDocument>().unwrap();
			let prefab = held(&mut world, root, path);
			SceneDocument::reopen(&mut world, host, &prefab, previous).unwrap();
			world
				.get::<SceneDocument>(host)
				.unwrap()
				.refusal()
				.cloned()
				.xpect_eq(expected);
		}
	}

	/// An edit made from a scene another runtime has moved since is laid over
	/// what that one saved, never written in its place.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn an_edit_keeps_what_it_never_saw() {
		let (mut world, _, root) = two_cards().await;
		let host = open(&mut world, root, "Card.bsx");
		// another runtime's edit of `a`, which this document never opens
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let parsers = DocParsers::of(&world);
		let other = parsers
			.body(&MediaBytes::new_bsx(CARD.replace("Health(1)", "Health(7)")))
			.unwrap();
		world
			.run_async_local_then(async move |_| {
				linked
					.write_patches(&parsers, &fwd_path!("Card.bsx"), &other)
					.await
			})
			.await
			.unwrap();
		edit(&mut world, host, |scene| {
			entities(scene)
				.insert_component(key(B), &HEALTH, 9u64)
				.unwrap();
		})
		.unwrap();
		for _ in 0..8 {
			world.update_local();
			AsyncRunner::settle_async_tasks(&mut world).await;
		}
		for site in instances(&mut world, "Card.bsx") {
			[A, B]
				.map(|name| {
					world.get::<Health>(entity(&world, site, name)).unwrap().0
				})
				.xpect_eq([7, 9]);
		}
	}

	/// An edit taken back before the page reloads what it was merged into is
	/// taken back there too, what the other runtime saved kept.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn a_merged_edit_is_taken_back_before_its_reload() {
		let (mut world, _, root) = two_cards().await;
		let host = open(&mut world, root, "Card.bsx");
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let parsers = DocParsers::of(&world);
		let other = parsers
			.body(&MediaBytes::new_bsx(CARD.replace("Health(1)", "Health(7)")))
			.unwrap();
		world
			.run_async_local_then(async move |_| {
				linked
					.write_patches(&parsers, &fwd_path!("Card.bsx"), &other)
					.await
			})
			.await
			.unwrap();
		let settle = async |world: &mut World| {
			for _ in 0..8 {
				world.update_local();
				AsyncRunner::settle_async_tasks(world).await;
			}
		};
		let set = |world: &mut World, health: u64| {
			edit(world, host, move |scene| {
				entities(scene)
					.insert_component(key(B), &HEALTH, health)
					.unwrap();
			})
			.unwrap();
		};
		// the reload of the merged scene waits
		world.entity_mut(root).insert(PackageLoading);
		set(&mut world, 9);
		settle(&mut world).await;
		world
			.get::<SceneDocument>(host)
			.unwrap()
			.is_written()
			.xpect_true();
		set(&mut world, 2);
		settle(&mut world).await;
		world.entity_mut(root).remove::<PackageLoading>();
		settle(&mut world).await;
		for site in instances(&mut world, "Card.bsx") {
			[A, B]
				.map(|name| {
					world.get::<Health>(entity(&world, site, name)).unwrap().0
				})
				.xpect_eq([7, 2]);
		}
	}

	/// A merged edit is undone in the scene it made alone: where another write
	/// moved that too, an undo would take the other back with it.
	#[beet_core::test]
	async fn a_merged_edit_is_undone_in_its_own_scene_alone() {
		for moves_again in [false, true] {
			let (mut world, _, root) = two_cards().await;
			let host = open(&mut world, root, "Card.bsx");
			let linked = world.get::<LinkedPackage>(root).unwrap().clone();
			let parsers = DocParsers::of(&world);
			let save = async |world: &mut World, a: u64, b: u64| {
				let scene = parsers
					.body(&MediaBytes::new_bsx(
						CARD.replace("Health(1)", &format!("Health({a})"))
							.replace("Health(2)", &format!("Health({b})")),
					))
					.unwrap();
				let (linked, parsers) = (linked.clone(), parsers.clone());
				world
					.run_async_local_then(async move |_| {
						linked
							.write_patches(
								&parsers,
								&fwd_path!("Card.bsx"),
								&scene,
							)
							.await
					})
					.await
					.unwrap();
			};
			let settle = async |world: &mut World| {
				for _ in 0..8 {
					world.update_local();
					AsyncRunner::settle_async_tasks(world).await;
				}
			};
			save(&mut world, 7, 2).await;
			// the reload of the merged scene waits
			world.entity_mut(root).insert(PackageLoading);
			edit(&mut world, host, |scene| {
				entities(scene)
					.insert_component(key(B), &HEALTH, 9u64)
					.unwrap();
			})
			.unwrap();
			settle(&mut world).await;
			let previous =
				world.entity_mut(host).take::<SceneDocument>().unwrap();
			world.entity_mut(host).despawn();
			if moves_again {
				save(&mut world, 8, 9).await;
			}
			world.entity_mut(root).remove::<PackageLoading>();
			settle(&mut world).await;

			let prefab = held(&mut world, root, "Card.bsx");
			let host = world.spawn(ChildOf(root)).id();
			SceneDocument::reopen(&mut world, host, &prefab, previous).unwrap();
			world
				.get::<EditHistory>(host)
				.unwrap()
				.can_undo()
				.xpect_eq(!moves_again);
		}
	}

	/// An edit of an entity another runtime removed is left out, saying so.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn an_edit_of_what_is_gone_is_said_to_be() {
		let (mut world, _, root) = two_cards().await;
		let host = open(&mut world, root, "Card.bsx");
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let parsers = DocParsers::of(&world);
		let other = parsers
			.body(&MediaBytes::new_bsx("<section><a {Health(1)}/></section>"))
			.unwrap();
		world
			.run_async_local_then(async move |_| {
				linked
					.write_patches(&parsers, &fwd_path!("Card.bsx"), &other)
					.await
			})
			.await
			.unwrap();
		edit(&mut world, host, |scene| {
			entities(scene)
				.insert_component(key(B), &HEALTH, 9u64)
				.unwrap();
		})
		.unwrap();
		for _ in 0..8 {
			world.update_local();
			AsyncRunner::settle_async_tasks(&mut world).await;
		}
		world
			.get::<SceneDocument>(host)
			.unwrap()
			.refusal()
			.unwrap()
			.to_string()
			.xpect_contains("changed elsewhere")
			.xpect_contains(B);
	}

	/// An edit made as its runtime ends is written before it has.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test(timeout_ms = 20_000)]
	async fn an_edit_is_written_before_an_exit() {
		let (mut world, store, root) = two_cards().await;
		let host = open(&mut world, root, "Card.bsx");
		edit(&mut world, host, |scene| {
			entities(scene)
				.insert_component(key(B), &HEALTH, 9u64)
				.unwrap();
		})
		.unwrap();
		world.write_message(AppExit::Success);
		// the update the exit is seen in, and none after it
		world.update_local();
		let mut other =
			(AsyncPlugin, RecordPlugin, SceneStorePlugin).into_world();
		other
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Health>();
		let other_root = other.spawn_empty().id();
		let pds = PackageLoader::local_pds(&store);
		let name = world
			.get::<LinkedPackage>(root)
			.unwrap()
			.package()
			.package()
			.name
			.clone();
		other
			.run_async_local_then(async move |world| {
				LinkedPackage::open(
					PackageLoader::new(pds.package_space(name.as_str())?),
					&name,
					&PackageVariant::Branch(BranchName::MAIN),
				)
				.await?
				.build_entry(&world, other_root)
				.await
			})
			.await
			.unwrap();
		AsyncRunner::settle_async_tasks(&mut other).await;
		other
			.query_once::<&Health>()
			.into_iter()
			.filter(|health| **health == Health(9))
			.count()
			.xpect_eq(2);
	}

	/// An applied edit is written as patches over the scene at its path
	/// where the package is read from: the instances here, already showing
	/// it, sit out the reload it signals, and a second runtime reading the
	/// package reloads.
	///
	/// Its budget is wide since on wasm every case shares one thread, and
	/// the compile and release cases beside it hold that thread for a second
	/// at a time while this one crosses several frames of async writes.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn an_edit_is_written_for_every_runtime() {
		let (mut world, store, root) = two_cards().await;
		let host = open(&mut world, root, "Card.bsx");
		edit(&mut world, host, |scene| {
			entities(scene)
				.insert_component(key(B), &HEALTH, 9u64)
				.unwrap();
		})
		.unwrap();
		for _ in 0..8 {
			world.update_local();
			AsyncRunner::settle_async_tasks(&mut world).await;
		}
		// the document is named as its written patches name it, and this
		// runtime followed its own write to them
		let edited = world.get::<SceneDocument>(host).unwrap().cid().clone();
		edited.xpect_not_eq(
			world
				.get::<LinkedPackage>(root)
				.unwrap()
				.package()
				.files()
				.scene(&fwd_path!("Card.bsx"))
				.unwrap()
				.record
				.body
				.clone(),
		);
		let relinked = world.get::<LinkedPackage>(root).unwrap().clone();
		relinked
			.package()
			.scene(&DocPath::from(fwd_path!("Card.bsx")))
			.unwrap()
			.1
			.xpect_eq(edited.clone());
		// this runtime's uses sit the reload out
		let built = instances(&mut world, "Card.bsx")
			.iter()
			.map(|site| world.get::<Activation>(*site).unwrap().root)
			.collect::<Vec<_>>();
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::reload(&world, root, false).await
			})
			.await
			.unwrap();
		instances(&mut world, "Card.bsx")
			.iter()
			.map(|site| world.get::<Activation>(*site).unwrap().root)
			.collect::<Vec<_>>()
			.xpect_eq(built);
		// a second runtime over the same store reloads into the edit
		let mut other =
			(AsyncPlugin, RecordPlugin, SceneStorePlugin).into_world();
		other
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Health>();
		let other_root = other.spawn_empty().id();
		let pds = PackageLoader::local_pds(&store);
		let name = relinked.package().package().name.clone();
		other
			.run_async_local_then(async move |world| {
				LinkedPackage::open(
					PackageLoader::new(pds.package_space(name.as_str())?),
					&name,
					&PackageVariant::Branch(BranchName::MAIN),
				)
				.await?
				.build_entry(&world, other_root)
				.await
			})
			.await
			.unwrap();
		AsyncRunner::settle_async_tasks(&mut other).await;
		other
			.query_once::<&Health>()
			.into_iter()
			.filter(|health| **health == Health(9))
			.count()
			.xpect_eq(2);
	}
}
