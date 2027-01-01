//! Page `<footer>` widget — copyright, build info, and a default slot.
use crate::prelude::*;
use beet_core::prelude::*;

/// A page `<footer>` displaying the copyright from [`RuntimeConfig`], its
/// version where the package declares one, and the launch stage from
/// [`BootstrapConfig`] outside prod.
#[template(system)]
pub fn Footer(pkg_config: Res<RuntimeConfig>) -> impl Bundle {
	let RuntimeConfig { title, version, .. } = &*pkg_config;
	let bootstrap = BootstrapConfig::get();

	let current_year = Date::today().civil().0;
	let footer_text = format!("© {title} {current_year}");

	// the version and the stage, facts of the launch every process serving
	// or booting the page agrees on; a build profile is the binary's, and a
	// release wasm adopting a debug server's page would have to repaint it
	let build_text = version
		.iter()
		.map(|version| format!("v{version}"))
		.chain(
			(!bootstrap.is_prod())
				.then(|| format!("stage={}", bootstrap.stage)),
		)
		.collect::<Vec<_>>()
		.join(" | ");

	// a flex row lays the items out on the web and in the terminal, ignoring
	// the spaces between them, which keep them apart where nothing else does,
	// ie markdown, where adjacent spans run together
	rsx! {
		<footer id="page-footer" {Classes::new([classes::PRINT_HIDDEN])}>
			<span {Classes::new([classes::FOOTER_SIDE])}><slot/></span>" "
			<span>{footer_text}</span>" "
			<span {Classes::new([classes::FOOTER_SIDE, classes::TEXT_RIGHT])}>{build_text}</span>
		</footer>
	}
}
