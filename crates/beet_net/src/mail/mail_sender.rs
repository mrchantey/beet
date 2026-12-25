//! [`MailSender`]: a message, and whoever carries it.
use alloc::sync::Arc;
use beet_core::prelude::*;

/// The address of a mailbox, `name@domain`, holding nothing that could end
/// the header or the command it is written into.
#[derive(Debug, Clone, PartialEq, Eq, Hash, StringPrimitive)]
pub struct MailAddress(SmolStr);

impl MailAddress {
	/// The longest address mail is sent to, RFC 5321.
	const MAX_LEN: usize = 254;

	/// Whether `text` is meant as an address rather than a handle, which
	/// some write with an `@` before it.
	pub fn is_named(text: &str) -> bool {
		text.trim().find('@').is_some_and(|index| index > 0)
	}

	/// The mailbox `address` names, its domain in lower case. Whether anyone
	/// reads it only a message answered says.
	///
	/// ```
	/// # use beet_net::prelude::*;
	/// # use beet_core::prelude::*;
	/// MailAddress::parse(" Ada@Example.COM ")
	/// 	.unwrap()
	/// 	.as_str()
	/// 	.xpect_eq("Ada@example.com");
	/// for other in ["ada", "@example.com", "ada@localhost", "a b@example.com"]
	/// {
	/// 	MailAddress::parse(other).unwrap_err();
	/// }
	/// ```
	pub fn parse(address: &str) -> Result<Self> {
		let address = address.trim();
		let fits = |text: &str, others: &str| {
			!text.is_empty()
				&& !text.starts_with('.')
				&& !text.ends_with('.')
				&& !text.contains("..")
				&& text.chars().all(|letter| {
					letter.is_ascii_alphanumeric() || others.contains(letter)
				})
		};
		match address.rsplit_once('@') {
			Some((name, domain))
				if address.len() <= Self::MAX_LEN
					&& fits(name, ".!#$%&'*+/=?^_`{|}~-")
					&& fits(domain, ".-")
					&& domain.contains('.') =>
			{
				Self(format!("{name}@{}", domain.to_lowercase()).into()).xok()
			}
			_ => bevybail!("`{address}` is not an email address"),
		}
	}
}

/// One message to one person, in plain text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mail {
	/// Who it is to.
	pub to: MailAddress,
	/// Its subject, one line.
	pub subject: String,
	/// What it says.
	pub text: String,
}

impl Mail {
	/// A message to `to`.
	pub fn new(
		to: MailAddress,
		subject: impl Into<String>,
		text: impl Into<String>,
	) -> Self {
		Self {
			to,
			// a line break would begin another header
			subject: subject
				.into()
				.split(char::is_control)
				.collect::<Vec<_>>()
				.join(" "),
			text: text.into(),
		}
	}
}

/// Whoever carries a runtime's mail, landed on the entity declaring a
/// [`MailProvider`], ie `<SesMail/>`.
///
/// ```
/// # use beet_net::prelude::*;
/// # use beet_core::prelude::*;
/// # async_ext::block_on(async {
/// let memory = MemoryMail::default();
/// MailSender::new(memory.clone())
/// 	.send(Mail::new(
/// 		MailAddress::parse("ada@example.com").unwrap(),
/// 		"Your code",
/// 		"123456",
/// 	))
/// 	.await
/// 	.unwrap();
/// memory.sent()[0].text.as_str().xpect_eq("123456");
/// # });
/// ```
#[derive(Clone, Component)]
pub struct MailSender(Arc<dyn MailProvider>);

/// A way of sending mail behind a [`MailSender`].
pub trait MailProvider: 'static + Send + Sync {
	/// What carries it and who it is from, for a log: never a credential.
	fn describe(&self) -> String;

	/// Hand `mail` on, answering once whoever carries it has taken it.
	fn send(&self, mail: Mail) -> SendBoxedFuture<Result>;
}

impl core::fmt::Debug for MailSender {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_tuple("MailSender").field(&self.describe()).finish()
	}
}

impl MailSender {
	/// Send through `provider`.
	pub fn new(provider: impl MailProvider) -> Self { Self(Arc::new(provider)) }

	/// The hook of a declaration `T`, landing its sender beside it.
	pub fn on_insert<T: Clone + MailProvider + Component>(
		mut world: DeferredWorld,
		cx: HookContext,
	) {
		if let Some(provider) = world.get::<T>(cx.entity).cloned() {
			world
				.commands()
				.entity(cx.entity)
				.try_insert(Self::new(provider));
		}
	}

	/// What carries it and who it is from.
	pub fn describe(&self) -> String { self.0.describe() }

	/// Send `mail`.
	///
	/// ## Errors
	/// Errors where it was not taken. One taken may still not arrive.
	pub async fn send(&self, mail: Mail) -> Result { self.0.send(mail).await }
}
