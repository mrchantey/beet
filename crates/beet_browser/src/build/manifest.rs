use crate::prelude::*;
use beet_core::prelude::*;

/// The `manifest.json` of an extension, one for both browsers: each reads the
/// fields the other ignores.
pub struct ExtensionManifest;

impl ExtensionManifest {
	/// The first Chromium to await what a script put in a page answers in every
	/// form the provider uses.
	const CHROMIUM: &'static str = "125";
	/// The first Firefox to hold the sites a version 3 manifest names as it is
	/// installed.
	const FIREFOX: &'static str = "128.0";

	/// The feature of a runtime that is given Chromium's debugger, which a
	/// browser warns of as the extension is installed.
	pub const DEBUGGER: &'static str = "web_extension_full";

	/// The manifest of `package`, declared as `extension`, run by `runtime`,
	/// whose routes send what `sends` declare.
	///
	/// Its policy lets the extension reach itself and the hosts those name, and
	/// nothing else: no scene widens what the browser was told here.
	pub fn new(
		package: &Package,
		extension: &BrowserExtension,
		runtime: &Runtime,
		sends: &[Sends],
	) -> Value {
		let title = match extension.title.is_empty() {
			true => package.name.to_string(),
			false => extension.title.to_string(),
		};
		value!({
			"manifest_version": 3,
			"name": title.clone(),
			// a browser takes numbers alone, so a prerelease is told beside them
			"version": Version::new(
				package.version.major(),
				package.version.minor(),
				package.version.patch(),
			).to_string(),
			"version_name": package.version.to_string(),
			"minimum_chrome_version": Self::CHROMIUM,
			"browser_specific_settings": { "gecko": {
				"id": extension.gecko_id.to_string(),
				"strict_min_version": Self::FIREFOX,
				"data_collection_permissions": {
					"required": Self::collected(sends)
				}
			} },
			// Chromium runs it as a worker, Firefox as a page
			"background": {
				"type": "module",
				"service_worker": "background.js",
				"scripts": ["background.js"]
			},
			"permissions": Self::permissions(runtime),
			"optional_host_permissions": Self::sites(&extension.sites),
			"host_permissions": Self::sites(&extension.granted_sites),
			"action": { "default_title": title.clone() },
			// the panel, each browser's own
			"side_panel": { "default_path": "panel.html" },
			"sidebar_action": {
				"default_panel": "panel.html",
				"default_title": title,
				"open_at_install": false
			},
			// the panel's styles are written into the page the world renders
			"content_security_policy": {
				"extension_pages": format!(
					"default-src 'self'; script-src 'self' \
					 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; \
					 img-src 'self' data:; form-action 'self'; connect-src {}",
					Self::connected(sends)
				)
			}
		})
	}

	/// What it is given as it is installed. Whether its user stopped the
	/// debugger is stored, beside it alone.
	fn permissions(runtime: &Runtime) -> Value {
		let debugger = runtime
			.features
			.iter()
			.any(|feature| feature == Self::DEBUGGER)
			.then_some(["debugger", "storage"]);
		Value::new_list(
			["scripting", "sidePanel"]
				.into_iter()
				.chain(debugger.into_iter().flatten()),
		)
	}

	fn sites(sites: &[SitePattern]) -> Value {
		Value::new_list(sites.iter().map(|site| site.to_string()))
	}

	/// The hosts the extension may ask anything of, as its policy names them.
	fn connected(sends: &[Sends]) -> String {
		let mut sources = vec!["'self'".to_string()];
		for host in sends.iter().flat_map(Sends::hosts) {
			let source = match Url::is_loopback_host(host.as_str()) {
				true => format!("http://{host}:*"),
				false => format!("https://{host}"),
			};
			if !sources.contains(&source) {
				sources.push(source);
			}
		}
		sources.join(" ")
	}

	/// What Firefox tells its user is sent, in its own words.
	fn collected(sends: &[Sends]) -> Value {
		let sent = [
			(
				"personalCommunications",
				sends.iter().any(|sends| !sends.conversations.is_empty()),
			),
			(
				"websiteContent",
				sends.iter().any(|sends| !sends.pages.is_empty()),
			),
		]
		.into_iter()
		.filter(|(_, sent)| *sent)
		.map(|(name, _)| name)
		.collect::<Vec<_>>();
		match sent.is_empty() {
			true => value!(["none"]),
			false => Value::new_list(sent),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use beet_net::prelude::*;

	fn runtime(features: &[&str]) -> Runtime {
		Runtime {
			name: RuntimeName::parse("garden").unwrap(),
			platform: Platform::Browser,
			features: features.iter().map(|name| (*name).into()).collect(),
			size_budget_kib: None,
			crates: default(),
		}
	}

	#[beet_core::test]
	fn reaches_nothing_by_default() {
		let manifest = ExtensionManifest::new(
			&Package::new(
				PackageName::parse("garden").unwrap(),
				Version::parse("0.1.0-alpha.2").unwrap(),
			),
			&BrowserExtension {
				gecko_id: "garden@example.org".into(),
				..default()
			},
			&runtime(&["web_extension"]),
			&[],
		);
		manifest["permissions"]
			.clone()
			.xpect_eq(value!(["scripting", "sidePanel"]));
		manifest["name"].as_str().unwrap().xpect_eq("garden");
		manifest["version"].as_str().unwrap().xpect_eq("0.1.0");
		manifest["version_name"]
			.as_str()
			.unwrap()
			.xpect_eq("0.1.0-alpha.2");
		manifest["host_permissions"]
			.as_list()
			.unwrap()
			.xpect_empty();
		manifest["content_security_policy"]["extension_pages"]
			.as_str()
			.unwrap()
			.xpect_ends_with("connect-src 'self'");
	}

	/// What the entry's routes declare is all the browser lets out, and what
	/// Firefox tells its user of.
	#[beet_core::test]
	fn reaches_what_is_declared() {
		let sends = Sends {
			conversations: vec![
				HostPattern::new("model.example.org"),
				HostPattern::new("localhost"),
			],
			pages: vec![],
		};
		let manifest = ExtensionManifest::new(
			&Package::new(
				PackageName::parse("garden").unwrap(),
				Version::parse("0.1.0").unwrap(),
			),
			&BrowserExtension {
				sites: vec![SitePattern::new("https://www.example.org/*")],
				..default()
			},
			&runtime(&["web_extension_full"]),
			&[sends.clone(), sends],
		);
		manifest["permissions"].clone().xpect_eq(value!([
			"scripting",
			"sidePanel",
			"debugger",
			"storage"
		]));
		manifest["content_security_policy"]["extension_pages"]
			.as_str()
			.unwrap()
			.xpect_ends_with(
				"connect-src 'self' https://model.example.org \
				 http://localhost:*",
			);
		manifest["browser_specific_settings"]["gecko"]
			["data_collection_permissions"]["required"]
			.xpect_eq(value!(["personalCommunications"]));
		manifest["optional_host_permissions"]
			.xpect_eq(value!(["https://www.example.org/*"]));
	}
}
