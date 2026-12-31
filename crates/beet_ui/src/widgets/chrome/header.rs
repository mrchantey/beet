//! Page `<header>` widget — app bar with a title link and a `<nav>` slot.
use crate::prelude::*;
use beet_core::prelude::*;

/// A page `<header>` with a title link to `home_route` (defaults to `/`) and
/// a `<nav>` slot for navigation links.
///
/// The title defaults to the site name ([`RuntimeConfig::title`]), bound through
/// a `$res:RuntimeConfig.title` [`ResourceFieldRef`] rather than snapshotted, so
/// it stays live with the resource and never picks up a per-route title. The
/// `title` slot replaces it inside the link, ie with a logo, the link keeping the
/// site name as its label for whoever cannot see the picture.
///
/// The `leading` slot holds an optional control left of the title (eg a
/// [`MenuButton`](crate::prelude::MenuButton)); the default slot sits between
/// the leading cluster and the `nav`.
#[template(system)]
pub fn Header(
	#[prop] home_route: String,
	pkg_config: Res<RuntimeConfig>,
) -> impl Bundle {
	let title = pkg_config.title.clone();
	let home_route = if home_route.is_empty() {
		"/".to_string()
	} else {
		home_route
	};
	rsx! {
		<header {Classes::new([classes::APP_BAR, classes::PRINT_HIDDEN])}>
			<div {Classes::new([classes::APP_BAR_LEADING])}>
				<slot name="leading"/>
				<a {Classes::new(["app-bar-title"])} href={home_route} aria-label={title.to_string()}>
					<slot name="title">{site_title(&title)}</slot>
				</a>
			</div>
			<slot/>
			<nav {Classes::new([classes::APP_BAR_NAV])}>
				<slot name="nav"/>
			</nav>
		</header>
	}
}

/// The bound text child of the header title link: a [`Value`] seeded with
/// [`RuntimeConfig::title`] (so SSR renders it before any sync) plus, under
/// `json`, a [`ResourceFieldRef`] keeping it live with the resource. This is the
/// Rust counterpart of `{$res:RuntimeConfig.title}`; without `json` it stays the
/// static seed.
fn site_title(title: &SmolStr) -> impl Bundle {
	let value = Value::new(title);
	#[cfg(feature = "json")]
	return (
		value,
		ResourceFieldRef::new(DefId::of::<RuntimeConfig>(), "title"),
	);
	#[cfg(not(feature = "json"))]
	return value;
}

/// A [`Header`] `nav` link to the package's source repository
/// ([`RuntimeConfig::repository`]), labelled by its forge, ie `GitHub`, else
/// `Source`. Renders nothing when the package names no repository, so a shell
/// places it unconditionally.
#[template(system)]
pub fn RepositoryLink(pkg_config: Res<RuntimeConfig>) -> impl Bundle {
	let link = pkg_config.repository.as_ref().map(|repository| {
		let label = forge_label(repository);
		rsx! {
			<Link href={repository.to_string()} variant=ButtonVariant::Text>{label}</Link>
		}
	});
	rsx! { {link} }
}

/// The name a repository link shows: its forge's, else `Source`.
fn forge_label(repository: &Url) -> &'static str {
	match repository
		.host()
		.map(|host| host.trim_start_matches("www."))
	{
		Some("github.com") => "GitHub",
		Some("codeberg.org") => "Codeberg",
		Some("gitlab.com") => "GitLab",
		Some("tangled.org" | "tangled.sh") => "Tangled",
		_ => "Source",
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Render `<RepositoryLink/>` against a package naming `repository`.
	fn render(repository: Option<&str>) -> String {
		let mut world = world_ext::ui_world();
		world.insert_resource(RuntimeConfig {
			repository: repository.map(Url::coerce),
			..default()
		});
		let root = world
			.spawn_template(rsx! { <RepositoryLink/> })
			.unwrap()
			.id();
		crate::widgets::test_ext::render_world(&mut world, root)
	}

	/// A logo alone still says whose it is.
	#[beet_core::test]
	fn labels_a_pictured_title() {
		let mut world = world_ext::ui_world();
		world.insert_resource(RuntimeConfig {
			title: "Garden".into(),
			..default()
		});
		let root = world
			.spawn_template(rsx! {
				<Header><img slot="title" src="logo.svg" alt=""/></Header>
			})
			.unwrap()
			.id();
		crate::widgets::test_ext::render_world(&mut world, root)
			.xpect_contains("aria-label=\"Garden\"");
	}

	#[beet_core::test]
	fn links_the_repository_by_its_forge() {
		render(Some("https://github.com/mrchantey/beet"))
			.xpect_contains("href=\"https://github.com/mrchantey/beet\"")
			.xpect_contains("GitHub");
		render(Some("https://git.example.com/beet")).xpect_contains("Source");
		render(None).xnot().xpect_contains("<a");
	}
}
