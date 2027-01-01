//! [`PermissionRequest`]: the permissions a package requests where a record
//! of the user's it is not authorized for is bound, and [`AuthorizeRequest`],
//! the user's Allow.
#[cfg(feature = "records")]
use super::named_record::NamedRecords;
#[cfg(feature = "records")]
use super::record_rows::RecordRows;
use beet_core::prelude::*;
#[cfg(feature = "records")]
use beet_net::prelude::*;

/// The permissions a package requests, on an entity bound
/// to a record of the user's collection the package is not authorized for,
/// beside its [`RecordFailure`], `unauthorized`, its element reading the
/// default: shown in place by a permission prompt, Allow an
/// [`AuthorizeRequest`], and Not now this removed, writing nothing, so the
/// next visit prompts again. Prompted at first use since a package has no
/// install, visiting being running it.
///
/// Never authored and never reflected, so a package's markup cannot spawn
/// one, nor its script authorize one.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
pub struct PermissionRequest {
	/// The package requesting, by account and name.
	pub package: PackageAddress,
	/// The collection requested.
	pub collection: Nsid,
	/// Where it lives.
	pub from: CollectionSource,
	/// The permissions the package's entry requests of it.
	pub permissions: Vec<Permission>,
	/// What the collection's lexicon says it is.
	pub description: Option<SmolStr>,
	/// How the runtime answers it, by whether it has a home to keep an
	/// authorization in.
	pub answer: PermissionAnswer,
}

/// How a runtime answers a [`PermissionRequest`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum PermissionAnswer {
	/// Prompt the user, Allow writing the authorization to the home the
	/// runtime designates.
	Prompt,
	/// Show the refusal: no home is designated here, ie a one-shot render,
	/// so nothing could keep an authorization.
	#[default]
	Refuse,
}

impl PermissionRequest {
	/// Every action the permissions allow, sorted.
	pub fn actions(&self) -> Vec<PermissionAction> {
		let mut actions = self
			.permissions
			.iter()
			.flat_map(Permission::actions)
			.collect::<Vec<_>>();
		actions.sort();
		actions.dedup();
		actions
	}

	/// The request as the user reads it: `@did:plc:beet/shop requests
	/// permission to read org.beet.profile in your home`.
	pub fn summary(&self) -> String {
		format!(
			"{} requests permission to {} {} in {}",
			self.package,
			PermissionAction::list(&self.actions()),
			self.collection,
			self.from.described_second_person()
		)
	}

	/// What a refusal shows where it cannot prompt: `org.beet.profile in
	/// your home is not shared with @did:plc:beet/shop`.
	pub fn refusal(&self) -> String {
		format!(
			"{} in {} is not shared with {}",
			self.collection,
			self.from.described_second_person(),
			self.package
		)
	}

	/// Authorize what the request on the entity an [`AuthorizeRequest`]
	/// names requests, in the user's home, then place every record and list
	/// every list of the package's requesting the same collection again,
	/// read through the authorization.
	#[cfg(feature = "records")]
	pub(crate) fn authorize(
		ev: On<AuthorizeRequest>,
		requests: Query<&PermissionRequest>,
		homes: NearestTablesQuery<HomeTableStore>,
		mut commands: Commands,
	) -> Result {
		let request = requests.get(ev.entity)?.clone();
		let authorizations = Authorizations::nearest(&homes, ev.entity)?;
		let entity = ev.entity;
		commands.queue(move |world: &mut World| {
			let Ok(mut entity_mut) = world.get_entity_mut(entity) else {
				return;
			};
			entity_mut.run_async_local(
				async move |entity: AsyncEntity| -> Result {
					authorizations
						.authorize(&request.package, &request.permissions)
						.await?;
					let collection = request.collection.clone();
					let requesting = entity
						.world()
						.with(move |world: &mut World| request.bound(world))
						.await;
					entity
						.world()
						.with(move |world: &mut World| {
							RecordRows::list_all(world, &collection)
						})
						.await;
					for (bound, id) in requesting {
						NamedRecords::place(&entity.world().entity(bound), id)
							.await?;
					}
					OK
				},
			);
		});
		OK
	}

	/// Every entity requesting what this requests, and the record each is
	/// bound to.
	#[cfg(feature = "records")]
	fn bound(&self, world: &mut World) -> Vec<(Entity, RecordId)> {
		world
			.query_once::<(Entity, &PermissionRequest, &Record)>()
			.into_iter()
			.filter(|(_, other, _)| {
				other.package == self.package
					&& other.collection == self.collection
					&& other.from == self.from
			})
			.filter_map(|(entity, _, record)| {
				record.id.clone().map(|id| (entity, id))
			})
			.collect()
	}
}

/// Authorize what the [`PermissionRequest`] on `entity` requests: the
/// user's Allow, written to their home as the [`AuthorizationRecord`] of its
/// package. Triggered by the permission prompt the runtime draws, never by
/// a package.
#[derive(Debug, Clone, EntityEvent)]
pub struct AuthorizeRequest {
	/// The entity carrying the request.
	pub entity: Entity,
}

#[cfg(all(test, feature = "records", feature = "compile", feature = "bsx"))]
mod test {
	use super::super::inline_record::test::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// The shop's entry, requesting two records of Ada's it does not own.
	const SHOP: &str = r#"<main>
	<Collection name="app.bsky.actor.profile" from="public" key="literal:self"/>
	<Collection name="org.beet.profile" from="home" key="literal:self"/>
	<p {Record{id:"app.bsky.actor.profile"}}>Hello {$record:displayName}</p>
	<p {Record{id:"org.beet.profile"}}>Shipping to {$record:city}</p>
</main>"#;

	/// A lexicon of one optional string field, standing in for its
	/// publisher's.
	fn lexicon(collection: &str, field: &str, description: &str) -> LexiconDoc {
		let mut set = LexiconSet::default();
		set.insert_collection(
			&Nsid::parse(collection).unwrap(),
			"literal:self",
			&ValueSchema::Struct(StructSchema {
				description: Some(description.into()),
				fields: vec![
					NamedFieldSchema::new(
						field,
						ValueSchema::String(default()),
					)
					.optional(),
				],
				..default()
			}),
		)
		.unwrap();
		set.get(collection).unwrap().clone()
	}

	/// The lexicons of both collections the shop requests.
	fn lexicons() -> PublishedLexicons {
		PublishedLexicons::default()
			.with_lexicon(lexicon(
				"app.bsky.actor.profile",
				"displayName",
				"A Bluesky profile.",
			))
			.with_lexicon(lexicon(
				"org.beet.profile",
				"city",
				"Where you live, for deliveries.",
			))
	}

	/// Ada's home and public repo, each holding her profile.
	struct Ada {
		home: TableStore,
		public: TableStore,
	}

	impl Ada {
		async fn new() -> Self {
			let ada = Self {
				home: TableStore::new(InMemoryTableStore::new()),
				public: TableStore::new(InMemoryTableStore::new()),
			};
			ada.plant(
				&ada.public,
				"app.bsky.actor.profile",
				value!({
					"displayName": "Ada"
				}),
			)
			.await;
			ada.move_to("Melbourne").await;
			ada
		}

		async fn plant(
			&self,
			store: &TableStore,
			collection: &str,
			value: Value,
		) {
			let collection = Nsid::parse(collection).unwrap();
			Records::user(store.clone())
				.with_collection(collection.clone(), Owner::User)
				.put(&RecordId::named(collection, Rkey::SELF), value)
				.await
				.unwrap();
		}

		/// Ada's move, made in her home.
		async fn move_to(&self, city: &str) {
			self.plant(
				&self.home,
				"org.beet.profile",
				value!({ "city": city }),
			)
			.await;
		}

		/// The shop opened in Ada's runtime.
		async fn open(&self) -> World { self.open_entry(SHOP).await }

		/// The entry `main` opened in Ada's runtime.
		async fn open_entry(&self, main: &str) -> World {
			let home = self.home.clone();
			// the runtime's public repo, above the package it opens
			let mut world = unsettled_with(
				&[("main.bsx", main)],
				(self.public.clone(), PublicTableStore),
				|world| {
					world.insert_resource(lexicons());
					world.global_mut().insert((home, HomeTableStore));
				},
			)
			.await
			.unwrap();
			settle(&mut world).await;
			world
		}
	}

	/// The value each profile reads, public then home.
	fn shown(world: &mut World) -> Vec<Value> {
		let mut records = world
			.query_once::<&Record>()
			.into_iter()
			.filter_map(|record| {
				record
					.id
					.as_ref()
					.map(|id| (id.to_string(), record.value.clone()))
			})
			.collect::<Vec<_>>();
		records.sort_by(|(a, _), (b, _)| a.cmp(b));
		records.into_iter().map(|(_, value)| value).collect()
	}

	fn request(world: &mut World) -> Option<(Entity, PermissionRequest)> {
		world
			.query_once::<(Entity, &PermissionRequest)>()
			.into_iter()
			.map(|(entity, request)| (entity, request.clone()))
			.next()
	}

	/// The profile's stages in Ada's runtime: the public profile read with
	/// no permission, the home one prompted for in place, Allow writing the
	/// authorization and reading it, the move to Hobart read through it with
	/// nothing copied, and a revoke prompting again on the next visit.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn prompts_authorizes_and_reads_through() {
		let ada = Ada::new().await;
		let mut world = ada.open().await;
		shown(&mut world)
			.xpect_eq(vec![value!({ "displayName": "Ada" }), value!({})]);
		let (bound, requested) = request(&mut world).unwrap();
		requested.answer.xpect_eq(PermissionAnswer::Prompt);
		requested.actions().xpect_eq(vec![PermissionAction::Read]);
		requested
			.description
			.clone()
			.xpect_eq(Some("Where you live, for deliveries.".into()));
		requested.summary().xpect_contains(
			"requests permission to read org.beet.profile in your home",
		);
		world
			.get::<RecordFailure>(bound)
			.unwrap()
			.kind
			.xpect_eq(RecordFailureKind::Unauthorized);

		world
			.entity_mut(bound)
			.trigger(|entity| AuthorizeRequest { entity });
		settle(&mut world).await;
		shown(&mut world)[1]
			.clone()
			.xpect_eq(value!({ "city": "Melbourne" }));
		request(&mut world).xpect_none();
		world.get::<RecordFailure>(bound).xpect_none();
		Authorizations::new(ada.home.clone())
			.list()
			.await
			.unwrap()
			.len()
			.xpect_eq(1);

		ada.move_to("Hobart").await;
		let mut world = ada.open().await;
		shown(&mut world)[1]
			.clone()
			.xpect_eq(value!({ "city": "Hobart" }));
		request(&mut world).xpect_none();

		let package =
			world.query_once::<&LinkedPackage>()[0].address().unwrap();
		Authorizations::new(ada.home.clone())
			.revoke(&package, None)
			.await
			.unwrap()
			.xpect_true();
		let mut world = ada.open().await;
		shown(&mut world)[1].clone().xpect_eq(value!({}));
		request(&mut world).xpect_some();
	}

	/// Where no home is designated, a one-shot render, the refusal is shown
	/// and no prompt.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_render_with_no_home_cannot_prompt() {
		let mut world = unsettled_with(&[("main.bsx", SHOP)], (), |world| {
			world.insert_resource(lexicons());
		})
		.await
		.unwrap();
		settle(&mut world).await;
		let (_, requested) = request(&mut world).unwrap();
		requested.answer.xpect_eq(PermissionAnswer::Refuse);
		requested.refusal().xpect_eq(
			"org.beet.profile in your home is not shared with ".to_string()
				+ requested.package.as_str(),
		);
	}

	/// A list of a collection Ada has not shared asks for it in place rather
	/// than raising, and lists her record once she allows it.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_listed_collection_prompts() {
		let ada = Ada::new().await;
		let mut world = ada
			.open_entry(
				r#"<main>
	<Collection name="org.beet.profile" from="home" key="literal:self"/>
	<ul bx:for="$collection:org.beet.profile"><li>{$record:city}</li></ul>
</main>"#,
			)
			.await;
		let (list, requested) = request(&mut world).unwrap();
		requested.answer.xpect_eq(PermissionAnswer::Prompt);
		world
			.get::<RecordFailure>(list)
			.unwrap()
			.kind
			.xpect_eq(RecordFailureKind::Unauthorized);
		world
			.entity_mut(list)
			.trigger(|entity| AuthorizeRequest { entity });
		settle(&mut world).await;
		request(&mut world).xpect_none();
		world.get::<RecordFailure>(list).xpect_none();
		shown(&mut world).xpect_eq(vec![value!({ "city": "Melbourne" })]);
	}
}
