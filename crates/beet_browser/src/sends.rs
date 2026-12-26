use beet_core::prelude::*;
use beet_net::prelude::*;

/// What a route sends of the pages it reads, and to which hosts. The runtime
/// reads the whole of a shared page and sends only this.
///
/// It is checked twice, neither check relying on the other: by
/// [`send`](Self::send) against what this route declares, and as anything leaves
/// the runtime against every one the entry declared as it was built
/// ([`OutboundHosts`]), which nothing loaded since can add to. The browser holds
/// an extension to those too, by the policy its build writes, unless its users
/// sign in at any provider
/// ([`ExtensionSignIn`](crate::prelude::ExtensionSignIn)).
///
/// The hosts are what is enforced. What a request carries is its author's word
/// ([`SentContent`]), which nothing reads the request to check.
///
/// ```bsx
/// <AnswerWithModel {Sends{conversations:["model.example.org"]}}/>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct Sends {
	/// The hosts sent the messages of a conversation, their senders with them.
	pub conversations: Vec<HostPattern>,
	/// The hosts sent whatever a page holds.
	pub pages: Vec<HostPattern>,
}

/// What of a page a request carries, as [`Sends`] declares each and as the
/// route's author says of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SentContent {
	/// Messages and their senders.
	Conversation,
	/// Whatever a page holds.
	Page,
}

impl Sends {
	/// Every host sent anything.
	pub fn hosts(&self) -> impl Iterator<Item = &HostPattern> {
		self.conversations.iter().chain(&self.pages)
	}

	/// Send `request`, which carries `content`, where the route `caller` or one
	/// above it declares that it may be.
	///
	/// ## Errors
	/// Errors with a `403` where none does, nothing sent, or as the request
	/// fails. A host that redirects is an error, since the next was never
	/// declared.
	pub async fn send(
		caller: &AsyncEntity,
		content: SentContent,
		request: Request,
	) -> Result<Response> {
		let declared = caller
			.with_state::<AncestorQuery<&Sends>, _>(|entity, sends| {
				sends.get(entity).ok().cloned()
			})
			.await?
			.unwrap_or_default();
		declared.check(content, request.url())?;
		request.with_redirects(Redirects::None).send().await
	}

	/// Refuse `content` to any host but one declared for it, over https unless
	/// the host is this machine.
	fn check(&self, content: SentContent, url: &Url) -> Result {
		let (name, hosts) = match content {
			SentContent::Conversation => {
				("a conversation", &self.conversations)
			}
			SentContent::Page => ("a page", &self.pages),
		};
		let host = url.host().unwrap_or_default();
		if OutboundHosts::secured_host(url).is_some_and(|host| {
			hosts.iter().any(|pattern| pattern.matches(host))
		}) {
			return Ok(());
		}
		HttpError::new(
			StatusCode::FORBIDDEN,
			format!("sending {name} to `{host}` is not declared"),
		)
		.xinto::<BevyError>()
		.xerr()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// What is not declared is refused: another kind, another host, a host that
	/// only looks like one, and one declared but asked in the open.
	#[beet_core::test]
	fn refuses_what_is_not_declared() {
		let sends = Sends {
			conversations: vec![
				HostPattern::new("model.example.org"),
				HostPattern::new("*.example.net"),
				HostPattern::new("localhost"),
			],
			pages: vec![],
		};
		let check = |content: SentContent, url: &str| {
			sends.check(content, &Url::coerce(url)).is_ok()
		};
		use SentContent::*;
		check(Conversation, "https://model.example.org/v1").xpect_true();
		check(Conversation, "http://localhost:11434/v1").xpect_true();
		check(Page, "https://model.example.org/v1").xpect_false();
		check(Conversation, "https://elsewhere.example.org/").xpect_false();
		check(Conversation, "http://model.example.org/v1").xpect_false();
		check(Conversation, "https://elsewhere.example\\@a.example.net/")
			.xpect_false();
		Sends::default()
			.check(Conversation, &Url::coerce("https://model.example.org/"))
			.unwrap_err()
			.to_string()
			.xpect_contains("sending a conversation to `model.example.org`");
	}
}
