//! [`UserAccount`]: who is using a runtime, as a scene binds it, and what
//! their device says of it.
use beet_core::prelude::*;

/// The atproto account a runtime's user is signed in as, on the global
/// entity ([`World::global`]), where every binding reaches it:
///
/// ```html
/// <Show when=$entity:UserAccount/UserAccount.did>
/// 	<template>Signed in as {$entity:UserAccount/UserAccount.handle}</template>
/// 	<template slot="fallback">Reading as a visitor</template>
/// </Show>
/// ```
///
/// Kept only by a runtime that is one person's, a browser's or a terminal
/// serving nobody else: a server or a terminal over ssh is many people's at
/// once, so it holds none and a binding to it reads nothing, ie a page as its
/// server first renders it.
///
/// Signed in, the account's [`Pds`](crate::prelude::Pds) is on the global
/// entity too, so whatever declares no account of its own reads and writes
/// the user's. [`SignIn`] and [`SignOut`] change it.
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
	/// Where the user consents, while a terminal waits for them to. A browser
	/// leaves for it instead.
	pub consent: Option<SmolStr>,
	/// What the server keeping the account cannot do that the package asked
	/// of it, and what works without, in words for its user.
	pub lacks: Option<SmolStr>,
}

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

	/// Land this as who `world`'s user is, whatever is theirs read again
	/// where it is another account ([`UserAccountChanged`]).
	pub fn land(self, world: &mut World) {
		let mut global = world.global_mut();
		let last = global.get::<Self>().and_then(|last| last.did.clone());
		let is_changed = last != self.did;
		global.insert(self);
		if is_changed {
			world.trigger(UserAccountChanged);
		}
	}
}

/// The [`UserAccount`] is another account or none, or the same signed in
/// afresh, its [`Pds`](crate::prelude::Pds) already landed or gone, so
/// whatever was read through the last is read again.
#[derive(Debug, Clone, Copy, Event)]
pub struct UserAccountChanged;

/// On the global entity beside its [`UserAccount`]: who the user is was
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
