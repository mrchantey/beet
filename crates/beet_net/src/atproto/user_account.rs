//! [`UserAccount`]: who is using a runtime, as a scene binds it, and what
//! their device says of it.
use beet_core::prelude::*;

/// The atproto account a user is signed in as, on the entity standing for
/// them: the global one ([`World::global`]) of a runtime that is one person's,
/// a browser's or a terminal serving nobody else, and the surface of each
/// [`ConnectedUser`] of one that is many people's at once. Every binding of
/// what is shown to them reaches it ([`AncestorQuery`]):
///
/// ```html
/// <Show when=$entity:UserAccount/UserAccount.did>
/// 	<template>Signed in as {$entity:UserAccount/UserAccount.handle}</template>
/// 	<template slot="fallback">Reading as a visitor</template>
/// </Show>
/// ```
///
/// A page a server renders is nobody's yet, so a binding to it there reads
/// nothing.
///
/// Signed in, the account's [`Pds`](crate::prelude::Pds) is beside it, so
/// whatever declares no account of its own reads and writes the user's.
/// [`SignIn`] and [`SignOut`] change it.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct UserAccount {
	/// The account, `None` for a visitor.
	pub did: Option<Did>,
	/// The name it is known by, `None` where it was signed in by did.
	pub handle: Option<SmolStr>,
	/// Why the last sign in failed, or the session ended, in words for its
	/// user.
	pub failure: Option<SmolStr>,
	/// Where the user consents, while a terminal waits for them to, or for
	/// the answer they paste back ([`SignInPaste`]). A browser leaves for it
	/// instead.
	pub consent: Option<SmolStr>,
	/// What the server keeping the account cannot do that the package asked
	/// of it, and what works without, in words for its user.
	pub lacks: Option<SmolStr>,
}

/// On the entity standing for the user: they have just come back to the page
/// they signed in from, which says so and takes this.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct SignInReturned;

impl UserAccount {
	/// What a package keeping records in its user's account says where the
	/// account's server keeps no private space.
	pub const NO_SPACE: &'static str = "The server keeping your account has no \
	                                    private spaces yet, so what you save \
	                                    here stays on this device and reaches \
	                                    no other of yours. Everything else \
	                                    works.";

	/// What it says there where the account is the only place for them.
	pub const NO_STORE: &'static str = "The server keeping your account has no \
	                                    private spaces yet, which is where this \
	                                    page keeps what you make, so nothing \
	                                    you change here is saved. Everything \
	                                    you can read still works.";

	/// What the user is called, their handle or else their did, `None` for a
	/// visitor.
	pub fn name(&self) -> Option<SmolStr> {
		let did = self.did.as_ref()?;
		self.handle
			.clone()
			.unwrap_or_else(|| SmolStr::new(did.as_str()))
			.xsome()
	}

	/// The entity standing for the one user of a runtime that is theirs, a
	/// browser's or a terminal's.
	pub async fn of_runtime(world: &AsyncWorld) -> AsyncEntity {
		let user = world.with(|world: &mut World| world.global().id()).await;
		world.entity(user)
	}

	/// Land this as who `user` stands for, whatever is theirs read again
	/// where it is another account ([`UserAccountChanged`]).
	pub fn land(self, user: &mut EntityWorldMut) {
		let last = user.get::<Self>().and_then(|last| last.did.clone());
		let is_changed = last != self.did;
		user.insert(self);
		if is_changed {
			user.trigger(|entity| UserAccountChanged { entity });
		}
	}

	/// Land nobody as who `user` stands for, told `err`, why their account did
	/// not open, rather than keeping their page from them.
	pub async fn land_failure(user: &AsyncEntity, err: &BevyError) {
		warn!("a user's account did not open: {err}");
		let failure =
			SmolStr::new(BevyhowError::unlocated(&err.to_string())).xsome();
		user.with(move |mut user: EntityWorldMut| {
			Self {
				failure,
				..default()
			}
			.land(&mut user);
		})
		.await
		// they left meanwhile
		.ok();
	}
}

/// The [`UserAccount`] is another account or none, or the same signed in
/// afresh, its [`Pds`](crate::prelude::Pds) already landed or gone, so
/// whatever was read through the last is read again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EntityEvent)]
pub struct UserAccountChanged {
	/// The entity standing for the user, the global one or the surface of a
	/// [`ConnectedUser`].
	pub entity: Entity,
}

/// On the surface of a [`ConnectedUser`] the server lets sign in: they finish
/// a sign in by pasting its answer back ([`AnswerSignIn`]).
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct SignInPaste {
	/// The key a sign in may be kept for, ie `SHA256:..`, `None` where they
	/// showed none and it lasts the connection.
	pub key: Option<SmolStr>,
}

/// Beside its [`UserAccount`]: who the user is was
/// changed, their name, their keys or the host that speaks for them, since
/// this device last looked, by them on another or by whoever else may. Read
/// from the public directory, which their host has no say in, as a page opens
/// and no more than once an hour.
///
/// Told only of a did more than one key may change, a person's own among them,
/// since its holder alone can undo it and only for three days. It stands
/// until they say it was them ([`AcceptIdentityChange`]).
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component)]
pub struct IdentityChange {
	/// When it was changed first of any time since they last saw it.
	pub changed: Timestamp,
	/// Until when a stronger key undoes all of it.
	pub undone_until: Timestamp,
}

/// The user says the [`IdentityChange`] they are shown was theirs.
#[derive(Debug, Clone, Copy, EntityEvent)]
pub struct AcceptIdentityChange {
	/// Any entity of the page asking.
	pub entity: Entity,
}
