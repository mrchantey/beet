//! [`ClientIoEvent`]: an event a channel carries as a message.

use beet_core::prelude::*;
use beet_ui::prelude::*;
use core::marker::PhantomData;

/// Which end of a channel sends a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientIoSender {
	/// A [`ClientIo`]'s, to its clients.
	Server,
	/// A client's, to the server it connected to.
	Client,
}

/// The defs registered as a [`ClientIoEvent`], each with the end that sends
/// it.
#[derive(Debug, Default, Resource)]
pub(crate) struct ClientIoEvents(HashMap<DefId, ClientIoSender>);

impl ClientIoEvents {
	/// Whether a message of `def` is `sender`'s to send. A server sends
	/// anything but a client's events, and a client those alone.
	pub(crate) fn accepts(&self, def: &DefId, sender: ClientIoSender) -> bool {
		match self.0.get(def) {
			Some(registered) => *registered == sender,
			None => sender == ClientIoSender::Server,
		}
	}
}

/// Reads a message of `E`'s def as an `E` and triggers it on the socket it
/// arrived on, a client of a [`ClientIo`] or a [`ClientIoConnection`]. One
/// parser serves every event type, registered per type by installing it with
/// the end that sends it:
///
/// ```ignore
/// app.install(ClientIoEvent::<StoreChange>::from_server());
/// ```
///
/// So an observer's target is who sent it, and a [`ClientIoSend`] there is the
/// answer to that client alone. Sent from the other side with
/// [`ClientIoSend::new`].
pub struct ClientIoEvent<E> {
	sender: ClientIoSender,
	_event: PhantomData<fn() -> E>,
}

impl<E> ClientIoEvent<E> {
	/// An event a server sends its clients.
	pub fn from_server() -> Self { Self::from_sender(ClientIoSender::Server) }

	/// An event a client sends its server, whoever the client is: what it
	/// asks is checked by whoever hears it.
	pub fn from_client() -> Self { Self::from_sender(ClientIoSender::Client) }

	fn from_sender(sender: ClientIoSender) -> Self {
		Self {
			sender,
			_event: PhantomData,
		}
	}
}

impl<E> Clone for ClientIoEvent<E> {
	fn clone(&self) -> Self { Self::from_sender(self.sender) }
}

impl<E> LexiconParser for ClientIoEvent<E>
where
	E: EntityTargetEvent + LexiconDef + DeserializeOwned,
{
	fn def(&self) -> DefId { E::DEF }

	fn parse(&mut self, cx: LexiconParseContext) -> Result {
		let event = Value::Map(cx.member.fields().clone()).into_serde::<E>()?;
		// the message's entity sits under the socket it arrived on
		let socket =
			cx.entity.get::<ChildOf>().map(ChildOf::parent).ok_or_else(
				|| bevyhow!("a `{}` arrived on no socket", E::DEF),
			)?;
		cx.entity.world_scope(|world| {
			world.entity_mut(socket).trigger_target(event);
		});
		Ok(())
	}
}

impl<E> Installer for ClientIoEvent<E>
where
	E: EntityTargetEvent + LexiconDef + DeserializeOwned,
{
	fn install(self, app: &mut App) {
		app.init_resource::<ClientIoEvents>()
			.world_mut()
			.resource_mut::<ClientIoEvents>()
			.0
			.insert(E::DEF, self.sender);
		LexiconParsers::register_on(app, self);
	}
}
