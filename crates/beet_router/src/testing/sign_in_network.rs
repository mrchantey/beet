//! [`SignInNetwork`], what signing in reaches past this machine.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::input::keyboard::Key;

/// The network past this machine as a tab signing in finds it: the directory of
/// accounts, the one provider and the resolver of names' TXT records, each
/// stood in for by a [`TestPds`] of this machine's. No other host answers, so a
/// sign in is known to need none.
pub struct SignInNetwork {
	/// The account publishing the lexicons.
	did: Did,
	/// Where the directory of accounts listens.
	directory: String,
	/// Where the provider listens.
	provider: String,
	lexicons: Vec<Nsid>,
}

impl SignInNetwork {
	/// The host of the provider, which lends the names beneath its own.
	pub const PROVIDER: &str = "pds.example";

	/// One whose provider and directory are `pds`'s.
	pub fn new(pds: &TestPds) -> Self {
		Self {
			did: pds.did.clone(),
			directory: pds.plc.url.clone(),
			provider: pds.url.clone(),
			lexicons: default(),
		}
	}

	/// Its provider another, listening at `provider`.
	pub fn with_provider(mut self, provider: String) -> Self {
		self.provider = provider;
		self
	}

	/// The lexicon of each of `collections` found published by the account of
	/// the PDS it was made of.
	pub fn with_lexicons(
		mut self,
		collections: impl IntoIterator<Item = Nsid>,
	) -> Self {
		self.lexicons.extend(collections);
		self
	}

	/// The function standing in for it, run in a page before its own scripts.
	fn script(&self) -> String {
		format!(
			"() => {{
				const real = globalThis.fetch;
				const answer = (name) => {records:?}.includes(name)
					? [{{ name, type: 16, TTL: 60, data: '\"did={did}\"' }}] : [];
				globalThis.fetch = (input, init) => {{
					const url = new URL(input.url ?? input, location.href);
					if (url.href.startsWith('{doh}')) {{
						const body = {{ Status: 0, Answer: answer(url.searchParams.get('name')) }};
						return Promise.resolve(new Response(JSON.stringify(body), {{
							headers: {{ 'content-type': 'application/dns-json' }},
						}}));
					}}
					for (const [service, local] of [['https://{service}', '{provider}'], ['{plc}', '{directory}']]) {{
						if (url.href.startsWith(service)) {{
							return real(local + url.href.slice(service.length), init);
						}}
					}}
					if (url.hostname !== '127.0.0.1') return Promise.reject(new TypeError('Failed to fetch'));
					return real(input, init);
				}};
			}}",
			records = self
				.lexicons
				.iter()
				.map(|collection| collection.lexicon_record())
				.collect::<Vec<_>>(),
			did = self.did,
			doh = DohResolver::CLOUDFLARE,
			service = Self::PROVIDER,
			provider = self.provider,
			plc = DidResolver::PLC_DIRECTORY,
			directory = self.directory,
		)
	}
}

impl BrowserHost {
	/// Every page opened from here on finds `network` past this machine.
	pub async fn stand_in(&self, network: &SignInNetwork) {
		self.add_preload_script(&network.script()).await.unwrap();
	}

	/// Submits `handle` in the open page's sign in, which leaves for its
	/// provider.
	pub async fn submit_handle(&mut self, handle: &str) {
		self.click_control("you.example.com").await;
		self.type_text(handle).await;
		self.press(Key::Enter).await;
	}

	/// Signs the account of `handle` in by the open page, its provider told
	/// yes.
	pub async fn sign_in_as(&mut self, handle: &str) {
		self.submit_handle(handle).await;
		self.wait_for("Sign in as").await;
		self.click_link("Approve").await;
		self.wait_for(&format!("Signed in as {handle}")).await;
	}

	/// Close the tab, the origin itself having failed nothing it was asked
	/// for. Each server of `beyond`, a url past it, refuses a request on its way
	/// to answering it, ie to hand out a nonce, and Firefox asks any site for a
	/// favicon.
	pub async fn close_signed_in(mut self, beyond: &[String]) {
		self.failed_responses()
			.into_iter()
			.filter(|response| {
				!response.contains("/favicon.ico")
					&& !beyond.iter().any(|url| response.contains(url.as_str()))
			})
			.collect::<Vec<_>>()
			.xpect_empty();
		self.allow_faults("Failed to load resource");
		self.close().await;
	}
}
