use crate::prelude::*;
use beet_core::prelude::*;

/// Plugin that registers all beet_net types for world serialization.
///
/// Includes [`StorePlugin`] for typed store and blob registration, the
/// reflected [`Request`] and [`Response`], the [`Fetch`] request leaf under
/// `action`,
/// [`AtprotoPlugin`] for account declarations under `dag_cbor` and, under
/// the `vault` feature, `SecretsPlugin` (which brings `VaultPlugin`) for the
/// `<Secrets>` declaration and the `vault` and `secrets` verbs.
#[derive(Default)]
pub struct NetPlugin;

impl Plugin for NetPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<StorePlugin>();
		// a request and its answer, reflected so a binding reads their parts
		app.register_type::<Request>().register_type::<Response>();
		// the request leaf, keeping its answer, on every target
		#[cfg(feature = "action")]
		app.register_type::<Fetch>();
		// the service browser and the responder's declaration, authorable on
		// every target, each driven by the platform's socket
		#[cfg(feature = "mdns")]
		app.install_types::<MdnsBrowserPlugin>()
			.register_type::<MdnsBrowser>()
			.register_type::<MdnsAdvertiser>();
		// the hosts an environment reaches, ie
		// `<Router {AllowedHosts{hosts:["example.org"]}}>`
		// the hosts each document needs, held to its site's own
		#[cfg(feature = "serde")]
		app.register_type::<SceneHosts>()
			.register_type::<PageHosts>();
		app.register_type::<AllowedHosts>()
			.register_type::<AllowedPorts>()
			.register_type::<AllowedHost>()
			.register_type::<HostPattern>();
		// the external-process leaf, its relative `cwd` resolved against a
		// local store; native std only, since it spawns a child process
		#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
		app.register_type::<crate::prelude::Command>();
		// a browser's tabs, the functions asked of a page, and the declaration
		// of a browser driven through WebDriver
		#[cfg(feature = "page")]
		app.install_types::<PagePlugin>().register_type::<Tab>();
		#[cfg(all(feature = "webdriver", not(target_arch = "wasm32")))]
		app.register_type::<webdriver::WebDriverBrowser>();
		// account declarations load in every build; their PDS needs `atproto`
		#[cfg(feature = "dag_cbor")]
		app.install_types::<AtprotoPlugin>();
		// whoever carries a runtime's mail, ie `<SesMail from="hi@example.com"/>`
		#[cfg(feature = "std")]
		app.install_types::<MailPlugin>();
		// a program's sessions ended with the runtime holding them
		#[cfg(all(feature = "std", feature = "json"))]
		app.install_types::<PtySessionPlugin>();
		#[cfg(feature = "vault")]
		app.install_types::<SecretsPlugin>();
		// a package's runtime key, so a stack declares `<RuntimeKey/>` and a
		// consumer names another by `{RuntimeKeyRef($entity:key)}`
		#[cfg(all(feature = "std", feature = "json"))]
		app.register_type::<RuntimeKey>()
			.register_type::<RuntimeKeyRef>()
			.register_type::<RuntimeKeyRefs>();
		// the read a route asks of a declared index, ie
		// `<Route path="query/senders" {(SqlSelect{sql:".."}, StoreRef($entity:index))}/>`
		#[cfg(feature = "sqlite")]
		app.register_type::<SqlSelect>()
			.register_type::<RowFormat>();
		// a forward proxy, ie `<ProxyServer {ProxyCredentialRef($entity:credential)}/>`
		#[cfg(feature = "proxy")]
		app.install_types::<ProxyServerPlugin>();
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Every type this crate's plugins register is named by a def id of its
	/// own.
	#[beet_core::test]
	fn names_every_stored_type_apart() {
		test_ext::def_ids_apart((
			MinimalPlugins,
			AsyncPlugin,
			NetPlugin,
			ServerPlugin,
		))
		.unwrap();
	}
}
