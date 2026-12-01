//! [`ClientIoEvent`]: an event a channel carries as a message.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_ui::prelude::*;
use core::marker::PhantomData;

/// Reads a message of `E`'s def as an `E` and triggers it on the channel it
/// arrived through, a [`ClientIo`] or a [`ClientIoConnection`], so a terminal
/// or a native runtime observes it as any other event. One parser serves
/// every event type, registered per type by installing it:
///
/// ```ignore
/// app.install(ClientIoEvent::<StoreChange>::default());
/// ```
///
/// Sent from the other side with [`ClientIoBroadcast::new`].
pub struct ClientIoEvent<E>(PhantomData<fn() -> E>);

impl<E> Default for ClientIoEvent<E> {
	fn default() -> Self { Self(PhantomData) }
}

impl<E> Clone for ClientIoEvent<E> {
	fn clone(&self) -> Self { Self(PhantomData) }
}

impl<E> LexiconParser for ClientIoEvent<E>
where
	E: EntityTargetEvent + LexiconDef + DeserializeOwned,
{
	fn nsid(&self) -> Nsid { E::NSID }

	fn parse(&mut self, cx: LexiconParseContext) -> Result {
		let event = Value::Map(cx.member.fields().clone()).into_serde::<E>()?;
		// the message's entity sits under the socket it arrived on, which is
		// the connection itself or a client of the channel
		let socket =
			cx.entity.get::<ChildOf>().map(ChildOf::parent).ok_or_else(
				|| bevyhow!("a `{}` arrived on no socket", E::NSID),
			)?;
		cx.entity.world_scope(|world| {
			let channel =
				match world.entity(socket).contains::<ClientIoConnection>() {
					true => socket,
					false => world
						.get::<ChildOf>(socket)
						.map(ChildOf::parent)
						.unwrap_or(socket),
				};
			world.entity_mut(channel).trigger_target(event);
		});
		Ok(())
	}
}

impl<E> Installer for ClientIoEvent<E>
where
	E: EntityTargetEvent + LexiconDef + DeserializeOwned,
{
	fn install(self, app: &mut App) { LexiconParsers::register_on(app, self); }
}
