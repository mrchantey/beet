//! [`UserFields`]: the fields a user sets of one component, at the
//! [`UserReach`] they apply.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Where a user's change to something its release froze applies (design
/// item 313), each reach a layer of [`SceneLayers`].
#[derive(
	Debug,
	Default,
	Clone,
	Copy,
	PartialEq,
	Eq,
	Hash,
	Reflect,
	serde::Serialize,
	serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
#[reflect(Default, Serialize, Deserialize)]
#[reflect(@ValueSchema::unit_enum("UserReach", ["site", "everywhere"]))]
pub enum UserReach {
	/// This site alone: a patch in the user's space for the package, setting the
	/// component where it stands.
	#[default]
	Site,
	/// Everywhere: the user's home record of the component's collection, laid
	/// over every component of its type in every package they open.
	Everywhere,
}

/// The fields the user sets of one component at one [`UserReach`], a sparse map
/// of its fields: a patch's set at the component's place, the user's home
/// record of its collection, or their session's.
///
/// A field it sets is kept even when it equals what the layers below show,
/// since it says "this value", and goes only by [`unset`](Self::unset) or
/// [`clear`](Self::clear), so a field the user never set follows its
/// author's next release.
#[derive(Debug, Clone, PartialEq, Get)]
pub struct UserFields {
	/// The component's def id.
	def: DefId,
	/// What keeps the fields.
	#[get(skip)]
	kept: KeptFields,
}

/// What keeps a [`UserFields`].
#[derive(Debug, Clone, PartialEq)]
enum KeptFields {
	/// A patch in the user's space for the package, its target the component
	/// where it stands.
	Site(SceneAddress),
	/// The user's home record of the component's collection.
	Home,
	/// The session's record of the component's collection, gone with it.
	Session,
}

impl UserFields {
	/// The fields set at `reach` of the `def` component on `entity`.
	///
	/// ## Errors
	/// Errors at [`UserReach::Site`] when no scene built `entity`, so no patch
	/// can name its place.
	pub fn new(
		world: &World,
		entity: Entity,
		def: DefId,
		reach: UserReach,
	) -> Result<Self> {
		let kept = match reach {
			UserReach::Site => {
				let place = SceneTarget::place(world, entity)?;
				let scene = place.scene().clone().ok_or_else(|| {
					bevyhow!("the place of {entity} names no scene")
				})?;
				SceneAddress::of_component(AddressComponent::Def(def.clone()))
					.with_place(place.place().clone())
					.with_scene(scene)
					.xmap(KeptFields::Site)
			}
			UserReach::Everywhere => KeptFields::Home,
		};
		Self { def, kept }.xok()
	}

	/// The fields the user's session sets of every `def` component it
	/// shows, ie a terminal session's theme, ending with the session.
	pub fn session(def: DefId) -> Self {
		Self {
			def,
			kept: KeptFields::Session,
		}
	}

	/// The collection the user's home and session keep the component's
	/// fields in.
	pub fn collection(&self) -> Nsid { self.def.collection() }

	/// The fields set, empty where none are.
	///
	/// ## Errors
	/// Errors as the read does.
	pub async fn read(&self, records: &Records) -> Result<Map> {
		let value = match &self.kept {
			KeptFields::Site(target) => match records.patch_at(target).await? {
				Some(patch) => match patch.op() {
					PatchOp::Set(value) => Some(value.clone()),
					_ => None,
				},
				None => None,
			},
			KeptFields::Home => records.home(&self.collection()).await?,
			KeptFields::Session => records.session(&self.collection()).await?,
		};
		match value {
			Some(Value::Map(map)) => map,
			_ => Map::default(),
		}
		.xok()
	}

	/// Set each of `fields` over what is set, the rest kept.
	///
	/// ## Errors
	/// Errors when nothing keeps `subject`'s records, and as the write does.
	pub async fn set(&self, subject: &AsyncEntity, fields: Map) -> Result {
		let records = Self::records(subject).await?;
		let mut set = self.read(&records).await?;
		for (key, value) in fields {
			set.insert(key, value);
		}
		self.write(subject, set).await
	}

	/// Unset each of `keys`, so the layers below show there again.
	///
	/// ## Errors
	/// Errors when nothing keeps `subject`'s records, and as the write does.
	pub async fn unset(
		&self,
		subject: &AsyncEntity,
		keys: impl IntoIterator<Item = SmolStr>,
	) -> Result {
		let records = Self::records(subject).await?;
		let mut set = self.read(&records).await?;
		let before = set.len();
		for key in keys {
			set.remove(key.as_str());
		}
		match set.len() == before {
			true => OK,
			false => self.write(subject, set).await,
		}
	}

	/// Set `fields` as the whole of what is set, every other field unset, in
	/// one write.
	///
	/// ## Errors
	/// Errors when nothing keeps `subject`'s records, and as the write does.
	pub async fn replace(&self, subject: &AsyncEntity, fields: Map) -> Result {
		Self::records(subject).await?;
		self.write(subject, fields).await
	}

	/// Unset every field, the patch or the home record removed.
	///
	/// ## Errors
	/// Errors when nothing keeps `subject`'s records, and as the write does.
	pub async fn clear(&self, subject: &AsyncEntity) -> Result {
		let records = Self::records(subject).await?;
		match self.read(&records).await?.is_empty() {
			true => OK,
			false => self.write(subject, Map::default()).await,
		}
	}

	/// Write `set` whole, an empty one removing what holds it.
	async fn write(&self, subject: &AsyncEntity, set: Map) -> Result {
		match (&self.kept, set.is_empty()) {
			(KeptFields::Site(target), true) => {
				SceneLayers::remove_patch(subject, target).await
			}
			(KeptFields::Site(target), false) => {
				let patch = PatchRecord::new(
					target.clone(),
					PatchOp::Set(Value::Map(set)),
				);
				SceneLayers::put_patch(subject, patch).await
			}
			(KeptFields::Home, true) => {
				SceneLayers::remove_home(subject, &self.collection()).await
			}
			(KeptFields::Session, is_empty) => {
				let id = RecordId::named(self.collection(), Rkey::SELF);
				let records = Self::records(subject)
					.await?
					.with_collection(self.collection(), Owner::User);
				match is_empty {
					true => records.remove(&id).await,
					false => records.put(&id, Value::Map(set)).await,
				}
			}
			(KeptFields::Home, false) => {
				SceneLayers::put_home(
					subject,
					&self.collection(),
					Value::Map(set),
				)
				.await
			}
		}
	}

	/// The records `subject` reads, refused where nothing keeps them.
	async fn records(subject: &AsyncEntity) -> Result<Records> {
		let id = subject.id();
		Records::of(subject).await?.ok_or_else(|| {
			bevyhow!("nothing keeps the records of {id}, so no field is set")
		})
	}
}

#[cfg(test)]
mod test {
	use super::super::scene_layers::test::Hue;
	use super::super::scene_layers::test::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// The fields `reach` sets of the hue on [`A`].
	async fn read(world: &mut World, root: Entity, reach: UserReach) -> Map {
		let a = entity(world, "main.bsx", A);
		let fields =
			UserFields::new(world, a, DefId::of::<Hue>(), reach).unwrap();
		let records = world
			.with_state::<RecordsQuery, _>(|query| query.of(root))
			.unwrap();
		fields.read(&records).await.unwrap()
	}

	/// Run `edit` over the fields `reach` sets of the hue on [`A`].
	async fn edit<Fut: 'static + Future<Output = Result>>(
		world: &mut World,
		root: Entity,
		reach: UserReach,
		edit: impl 'static + Send + FnOnce(UserFields, AsyncEntity) -> Fut,
	) {
		let a = entity(world, "main.bsx", A);
		let fields =
			UserFields::new(world, a, DefId::of::<Hue>(), reach).unwrap();
		with_entity(world, root, async move |root| edit(fields, root).await)
			.await;
	}

	/// A field set at this site lays over the component where it stands and
	/// keeps every field set before it; unset, the package's shows again,
	/// and cleared, the patch is gone.
	#[beet_core::test]
	async fn sets_and_unsets_at_this_site() {
		let (mut world, root) = load(&[("main.bsx", MAIN)]).await;
		world.entity_mut(root).insert((tables(), SessionTableStore));
		edit(&mut world, root, UserReach::Site, async |fields, root| {
			fields
				.set(&root, value!({ "hue": 300 }).into_map()?)
				.await?;
			fields.set(&root, value!({ "depth": 7 }).into_map()?).await
		})
		.await;
		hue(&mut world, A).xpect_eq(Hue { hue: 300, depth: 7 });
		Value::Map(read(&mut world, root, UserReach::Site).await)
			.xpect_eq(value!({ "hue": 300, "depth": 7 }));

		edit(&mut world, root, UserReach::Site, async |fields, root| {
			fields.unset(&root, [SmolStr::from("hue")]).await
		})
		.await;
		hue(&mut world, A).xpect_eq(Hue { hue: 1, depth: 7 });

		edit(&mut world, root, UserReach::Site, async |fields, root| {
			fields.clear(&root).await
		})
		.await;
		hue(&mut world, A).xpect_eq(Hue { hue: 1, depth: 2 });
		read(&mut world, root, UserReach::Site)
			.await
			.is_empty()
			.xpect_true();
		world
			.get::<LayeredScene>(root)
			.unwrap()
			.statuses()
			.is_empty()
			.xpect_true();
	}

	/// A field set everywhere is the user's home record, laid under this site's,
	/// and cleared it leaves the package's again.
	#[beet_core::test]
	async fn sets_everywhere_under_this_site() {
		let (mut world, root) = load(&[("main.bsx", MAIN)]).await;
		world.entity_mut(root).insert((tables(), SessionTableStore));
		world.global_mut().insert((tables(), HomeTableStore));
		edit(
			&mut world,
			root,
			UserReach::Everywhere,
			async |fields, root| {
				fields
					.set(&root, value!({ "hue": 200, "depth": 5 }).into_map()?)
					.await
			},
		)
		.await;
		hue(&mut world, A).xpect_eq(Hue { hue: 200, depth: 5 });
		edit(&mut world, root, UserReach::Site, async |fields, root| {
			fields.set(&root, value!({ "hue": 300 }).into_map()?).await
		})
		.await;
		hue(&mut world, A).xpect_eq(Hue { hue: 300, depth: 5 });
		read(&mut world, root, UserReach::Site)
			.await
			.len()
			.xpect_eq(1);

		edit(
			&mut world,
			root,
			UserReach::Everywhere,
			async |fields, root| fields.clear(&root).await,
		)
		.await;
		hue(&mut world, A).xpect_eq(Hue { hue: 300, depth: 2 });
		read(&mut world, root, UserReach::Everywhere)
			.await
			.is_empty()
			.xpect_true();
	}

	/// An author's release shows through every field the user did not set:
	/// the next build of a changed source, over the same tables, keeps the
	/// user's field and shows the author's new one.
	#[beet_core::test]
	async fn a_release_shows_through_the_fields_left_unset() {
		let tables = tables();
		let (mut world, root) = load(&[("main.bsx", MAIN)]).await;
		world
			.entity_mut(root)
			.insert((tables.clone(), SessionTableStore));
		edit(&mut world, root, UserReach::Site, async |fields, root| {
			fields.set(&root, value!({ "hue": 300 }).into_map()?).await
		})
		.await;
		hue(&mut world, A).xpect_eq(Hue { hue: 300, depth: 2 });

		let released = MAIN.replace("depth:2", "depth:9");
		let (mut world, root) = load(&[("main.bsx", &released)]).await;
		world.entity_mut(root).insert((tables, SessionTableStore));
		AsyncRunner::settle_async_tasks(&mut world).await;
		hue(&mut world, A).xpect_eq(Hue { hue: 300, depth: 9 });
	}

	/// A field set at this site stays with its package, while one set
	/// everywhere shows on a package never opened before.
	#[beet_core::test]
	async fn a_site_field_stays_with_its_package() {
		let (mut world, root) = load(&[("main.bsx", MAIN)]).await;
		world.entity_mut(root).insert((tables(), SessionTableStore));
		world.global_mut().insert((tables(), HomeTableStore));
		edit(&mut world, root, UserReach::Site, async |fields, root| {
			fields.set(&root, value!({ "hue": 300 }).into_map()?).await
		})
		.await;
		edit(
			&mut world,
			root,
			UserReach::Everywhere,
			async |fields, root| {
				fields.set(&root, value!({ "depth": 7 }).into_map()?).await
			},
		)
		.await;
		// another package, the same document, its own space
		let other = world.spawn((tables(), SessionTableStore)).id();
		build_onto(&mut world, &[("main.bsx", MAIN)], other).await;
		let mut hues = world
			.query_once::<&Hue>()
			.into_iter()
			.cloned()
			.collect::<Vec<_>>();
		hues.sort_by_key(|hue| hue.hue);
		hues.xpect_eq(vec![Hue { hue: 1, depth: 7 }, Hue {
			hue: 300,
			depth: 7,
		}]);
	}

	/// Everywhere with no home is refused by name.
	#[beet_core::test]
	async fn everywhere_needs_a_home() {
		let (mut world, root) = load(&[("main.bsx", MAIN)]).await;
		world.entity_mut(root).insert((tables(), SessionTableStore));
		let a = entity(&mut world, "main.bsx", A);
		let fields = UserFields::new(
			&world,
			a,
			DefId::of::<Hue>(),
			UserReach::Everywhere,
		)
		.unwrap();
		world
			.run_async_local_then(async move |world| {
				fields
					.set(&world.entity(root), value!({ "hue": 2 }).into_map()?)
					.await
			})
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no home keeps a record");
	}
}
