//! Resolving the PDS an entity reads and writes.
use crate::prelude::*;
use beet_core::prelude::*;

/// Names an account declared elsewhere in the document, so an entity outside
/// the account's subtree reaches its [`Pds`]: `{AccountRef($entity:beet_org)}`
/// beside an `<AtprotoAccount bx:ref="beet_org" ../>`.
#[derive(
	Debug, Clone, Copy, PartialEq, Eq, Component, Reflect, MapEntities,
)]
#[reflect(Component, MapEntities)]
pub struct AccountRef(#[entities] pub Entity);

/// The [`Pds`] an entity reads and writes: the nearest at or above it, a
/// tree built apart reached through its [`ScopeOf`], that carries a `Pds` (an
/// `<AtprotoAccount/>` or any other provider) or an [`AccountRef`] naming one,
/// else the account whoever it is shown to is signed in as ([`UserAccount`]).
/// An `<AtprotoAccount/>` whose `Pds` never landed is an error to what sits
/// beneath it, never passed over for an account further up or the user's.
#[derive(SystemParam)]
pub struct PdsQuery<'w, 's> {
	accounts: AncestorQuery<
		'w,
		's,
		AnyOf<(&'static Pds, &'static AtprotoAccount, &'static AccountRef)>,
	>,
	named:
		Query<'w, 's, (Option<&'static Pds>, Option<&'static AtprotoAccount>)>,
	users: Query<'w, 's, (), With<UserAccount>>,
	signed_in: AncestorQuery<'w, 's, &'static Pds, With<UserAccount>>,
}

impl PdsQuery<'_, '_> {
	/// The PDS `entity` resolves to, shaped to pass directly to
	/// [`AsyncEntity::with_world`].
	pub fn resolve(world: &mut World, entity: Entity) -> Result<Pds> {
		world.with_state::<PdsQuery, _>(|query| query.get(entity))
	}

	/// The PDS `entity` resolves to; an error naming the declaration it
	/// needs when there is none, or when a referenced account has not landed
	/// its PDS.
	pub fn get(&self, entity: Entity) -> Result<Pds> {
		match self.accounts.get(entity) {
			Ok((Some(pds), ..)) => pds.clone().xok(),
			Ok((None, Some(account), _)) => {
				Err(Self::unlanded(entity, account))
			}
			Ok((None, None, Some(AccountRef(account)))) => {
				match self.named.get(*account) {
					Ok((Some(pds), _)) => pds.clone().xok(),
					Ok((None, Some(declared))) => {
						Err(Self::unlanded(entity, declared))
					}
					_ => bevybail!(
						"entity {entity} names account {account}, which is no \
						 `<AtprotoAccount/>`"
					),
				}
			}
			_ => bevybail!(
				"entity {entity} has no PDS: declare it under an \
				 `<AtprotoAccount/>`, name one with \
				 `{{AccountRef($entity:account)}}`, or sign in"
			),
		}
	}

	/// Why `account`, which `entity` reads and writes as, has no PDS.
	fn unlanded(entity: Entity, account: &AtprotoAccount) -> BevyError {
		match (account.actor(), cfg!(feature = "atproto")) {
			(_, false) => bevyhow!(
				"entity {entity} is an `<AtprotoAccount/>`'s, which this \
				 build reaches no PDS of: link the `atproto` feature"
			),
			(Some(actor), true) => bevyhow!(
				"entity {entity} is the account's whose actor is `{actor}`, \
				 and it has no PDS: the actor's frontmatter gave it no \
				 `[AtprotoIdentity]`"
			),
			(None, true) => bevyhow!(
				"entity {entity} is an `<AtprotoAccount/>`'s that says \
				 nobody: name the document of its `actor`, or spread its \
				 `AtprotoIdentity`"
			),
		}
	}

	/// The PDS of the account `entity` declares, `None` where it declares
	/// none, never its user's.
	///
	/// ## Errors
	/// Errors as [`get`](Self::get) does where the account it declares has no
	/// PDS, so an account that is broken is never taken for none.
	pub fn declared(&self, entity: Entity) -> Result<Option<Pds>> {
		match self.is_user(entity) {
			true => None.xok(),
			false => self.get(entity).map(Some),
		}
	}

	/// The PDS of whoever `entity` is shown to, whatever account is declared
	/// above it: a page of a group's package acts as who is looking and never
	/// as the group. Where nobody is signed in it is
	/// [`get`](Self::get)'s.
	///
	/// ## Errors
	/// Errors as [`get`](Self::get) does.
	pub fn acting(&self, entity: Entity) -> Result<Pds> {
		match self.signed_in.get(entity) {
			Ok(pds) => pds.clone().xok(),
			Err(_) => self.get(entity),
		}
	}

	/// Whether `entity` declares no account at or above it, so what it reads
	/// and writes is its user's, or nobody's until they sign in.
	pub fn is_user(&self, entity: Entity) -> bool {
		self.accounts.get_entity(entity).map_or(true, |found| {
			found == self.accounts.global_entity() || self.users.contains(found)
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	fn resolves_by_ancestry_then_reference() {
		let mut world = CorePlugin::world();
		let account = world.spawn(Pds::temp()).id();
		let child = world.spawn(ChildOf(account)).id();
		let elsewhere = world.spawn(AccountRef(account)).id();
		let nested = world.spawn(ChildOf(elsewhere)).id();
		let orphan = world.spawn_empty().id();
		for entity in [account, child, elsewhere, nested] {
			PdsQuery::resolve(&mut world, entity)
				.unwrap()
				.id()
				.xpect_eq(EmulatorPds::ID);
		}
		PdsQuery::resolve(&mut world, orphan)
			.unwrap_err()
			.to_string()
			.xpect_contains("AccountRef");
		let is_user = |world: &mut World, entity| {
			world.with_state::<PdsQuery, _>(|query| query.is_user(entity))
		};
		is_user(&mut world, nested).xpect_false();
		is_user(&mut world, orphan).xpect_true();
		// an account that never landed is broken, never the user's
		let broken = world
			.spawn(
				AtprotoAccount::default()
					.with_actor(fwd_path!("actors/ada.md").into()),
			)
			.id();
		let beneath = world.spawn(ChildOf(broken)).id();
		let named = world.spawn(AccountRef(broken)).id();
		// signed in, what declares no account is the user's
		world.global_mut().insert(Pds::temp());
		PdsQuery::resolve(&mut world, orphan).unwrap();
		is_user(&mut world, orphan).xpect_true();
		for entity in [broken, beneath, named] {
			PdsQuery::resolve(&mut world, entity).unwrap_err();
			is_user(&mut world, entity).xpect_false();
		}
	}

	/// What a page under its package's account does is its user's.
	#[beet_core::test]
	fn acts_as_who_is_looking() {
		let did = |did: &str| Did::parse(did).unwrap();
		let account = |name: &str| {
			Pds::new(EmulatorPds::new(did(name), BlobStore::temp()))
		};
		let mut world = CorePlugin::world();
		let group = world.spawn(account("did:web:group.example")).id();
		let page = world.spawn(ChildOf(group)).id();
		let acting = |world: &mut World| {
			world
				.with_state::<PdsQuery, _>(|query| query.acting(page))
				.unwrap()
				.did()
				.clone()
		};
		acting(&mut world).xpect_eq(did("did:web:group.example"));
		world
			.global_mut()
			.insert((UserAccount::default(), account("did:web:ada.example")));
		acting(&mut world).xpect_eq(did("did:web:ada.example"));
		// whose package it is stays the group's
		PdsQuery::resolve(&mut world, page)
			.unwrap()
			.did()
			.xpect_eq(did("did:web:group.example"));
	}
}
