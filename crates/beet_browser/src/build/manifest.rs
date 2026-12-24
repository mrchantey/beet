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

	/// The manifest of `package`, declared as `extension`.
	///
	/// Its policy lets the extension reach nothing but itself: no scene widens
	/// what the browser was told here.
	pub fn new(package: &Package, extension: &BrowserExtension) -> Value {
		let title = match extension.title.is_empty() {
			true => package.name.to_string(),
			false => extension.title.to_string(),
		};
		value!({
			"manifest_version": 3,
			"name": title,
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
				"data_collection_permissions": { "required": ["none"] }
			} },
			// Chromium runs it as a worker, Firefox as a page
			"background": {
				"type": "module",
				"service_worker": "background.js",
				"scripts": ["background.js"]
			},
			"permissions": ["scripting"],
			"optional_host_permissions": ["*://*/*"],
			"host_permissions": Value::new_list(
				extension.sites.iter().map(|site| site.to_string()),
			),
			"content_security_policy": {
				"extension_pages": "default-src 'self'; script-src 'self' \
					'wasm-unsafe-eval'; connect-src 'self'"
			}
		})
	}
}

#[cfg(test)]
mod test {
	use super::*;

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
		);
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
}
