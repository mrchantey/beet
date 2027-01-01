//! An [`Actor`]'s page: the page their document serves as, opened by who they
//! are and closed by what credits them.
//!
//! An actor's document is served as any other is, by a
//! [`RoutesFolder`](crate::prelude::RoutesFolder), and its body says what they
//! can do. Everything else its page shows is already written elsewhere, so a
//! layout places it: [`ActorProfile`] reads the document's frontmatter and
//! [`ActorDocuments`] every document naming it among its
//! [`authors`](DocMeta::authors).
//!
//! ```bsx
//! <!-- main.bsx -->
//! <Route path="actors" {Layout(Document("templates/ActorLayout.bsx"))}>
//! 	<RoutesFolder src="actors"/>
//! </Route>
//!
//! <!-- actors/ada.md, its title who she is wherever she is credited -->
//! +++
//! title = "Ada Lovelace"
//! [Actor]
//! kind = "person"
//! +++
//!
//! <!-- templates/ActorLayout.bsx -->
//! <ActorProfile/>
//! <slot/>
//! <ActorDocuments/>
//! ```
//!
//! An agent's document is its definition, so serving it would set the agent to
//! work. Its page shows the definition as it is written and builds none of it
//! ([`ScenePage`](crate::prelude::ScenePage)).

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;

/// Who the page is of: their picture, their name, their account's handle
/// linking to it, and nothing where the page is no [`Actor`]'s.
///
/// Placed in the actor's document or a layout around it.
#[template(system)]
pub fn ActorProfile(
	stack: Res<RequestContextStack>,
	actors: ActorQuery,
	pages: DocumentPages,
) -> Result<impl Bundle> {
	let cx = stack.current()?;
	let profile = pages
		.document(cx.route())
		.map(|document| actors.find(cx.route(), &document.clone().into()))
		.transpose()?
		.flatten()
		.map(|actor| {
			let name = actor.name().to_string();
			let picture = actor.meta.image_url.as_ref().map(|src| {
				rsx! { <img src={src.to_string()} alt={name.clone()}/> }
			});
			let account = actor.identity.as_ref().map(|identity| {
				let href =
					format!("{}/profile/{}", FeedPost::WEB_APP, identity.did);
				let handle = format!("@{}", identity.handle);
				rsx! { <p><a href=href>{handle}</a></p> }
			});
			rsx! {
				{picture}
				<h1>{name}</h1>
				{account}
			}
		});
	rsx! { {profile} }.xok()
}

/// Every page of the url space crediting the [`Actor`] whose page this is on,
/// newest first, listed as a [`FolderIndex`] lists its entries, and nothing
/// where there are none.
///
/// Placed in the actor's document or a layout around it.
#[template(system)]
pub fn ActorDocuments(
	/// The card each renders as, as [`FolderIndex`]'s `item`.
	#[prop(default)]
	item: Option<DocPath>,
	stack: Res<RequestContextStack>,
	linked: LinkedPackageQuery,
	pages: DocumentPages,
	types: Res<AppTypeRegistry>,
	drafts: Res<DraftPolicy>,
) -> Result<impl Bundle> {
	let cx = stack.current()?;
	let linked = linked.get(cx.route())?;
	let filter = PageFilter::of_process(*drafts);
	let actor = pages.document(cx.route()).cloned().map(DocPath::from);
	let served = pages.pages(cx.router());
	let registry = types.read();
	let credited = linked
		.package()
		.files()
		.scenes()
		.filter(|(document, _)| served.contains_key(*document))
		.map(|(document, scene)| {
			FrontmatterMirror::new(document.clone(), &scene.meta, &registry)
		})
		.collect::<Result<Vec<_>>>()?
		.into_iter()
		.filter(|entry| {
			filter.browses(Some(entry.route()), entry.doc())
				&& entry
					.doc()
					.zip(actor.as_ref())
					.is_some_and(|(meta, actor)| meta.authors.contains(actor))
		})
		.collect::<Vec<_>>();
	let documents = SortOrder::parse("created desc")?
		.sort(credited, |entry, field| entry.sort_key(field))
		.into_iter()
		.map(|entry| entry.path().clone())
		.collect::<Vec<_>>();
	// an index naming nothing would list the actor's own folder
	let listing = (!documents.is_empty())
		.then(|| rsx! { <FolderIndex pin=documents item=item/> });
	rsx! { {listing} }.xok()
}

/// Each entry's thumbnail is the one its own page's frontmatter names.
impl ReachesHosts for ActorDocuments {
	fn hosts(&self) -> ReachedHosts { ReachedHosts::Any }
}

#[cfg(all(test, feature = "compile", feature = "markdown"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	const MAIN: &str = r#"<Router>
	<Route {Layout(Document("Layout.bsx"))} {FrontmatterBody{byline: true}}><RoutesFolder src="routes"/></Route>
	<RssFeed/>
	<SearchIndex/>
	<Route path="actors" {Layout(Document("ActorLayout.bsx"))}><RoutesFolder src="actors"/></Route>
</Router>"#;

	/// A site of two posts, one crediting `actors/beetlover.md`, whose title
	/// is `name`, and an agent.
	async fn site(name: &str) -> (World, Entity) {
		let mut world = syndication_world(Some("https://beetmania.beet.org"));
		let actor = format!(
			"+++\ntitle = \"{name}\"\nimage_url = \"/lover.png\"\n\n[Actor]\nkind = \"person\"\n\n[AtprotoIdentity]\nhandle = \"beetlover.beet.org\"\ndid = \"did:plc:xfhml5eyathkdgloyiresv4d\"\n+++\n\nAsk about beets."
		);
		let root = test_package::load_files(&mut world, &[
			("main.bsx", MAIN),
			(
				"ActorLayout.bsx",
				"<main><ActorProfile/><slot/><ActorDocuments/></main>",
			),
			(
				"Layout.bsx",
				"<html><RouteHead/><body><FrontmatterHeader/><slot/></body></html>",
			),
			("actors/beetlover.md", &actor),
			(
				"actors/field-hand.bsx",
				r#"<Actor kind="Agent" {DocMeta{title:"Field Hand"}}><p>"Survey the field."</p></Actor>"#,
			),
			(
				"routes/harvest.md",
				"+++\ntitle = \"Harvest\"\ncreated = \"2025-07-11\"\nauthors = [\"actors/beetlover.md\"]\n+++\n\nA good year.",
			),
			(
				"routes/varieties.md",
				"+++\ntitle = \"Varieties\"\ncreated = \"2025-08-11\"\n+++\n\nSixteen.",
			),
		])
		.await;
		(world, root)
	}

	async fn page(world: &mut World, root: Entity, path: &str) -> String {
		page_as(world, root, path, MediaType::Html).await
	}

	async fn page_as(
		world: &mut World,
		root: Entity,
		path: &str,
		media_type: MediaType,
	) -> String {
		world
			.entity_mut(root)
			.exchange(
				Request::get(path)
					.with_header::<header::Accept>(vec![media_type]),
			)
			.await
			.unwrap_str()
			.await
	}

	/// An actor's page is their name, picture, handle, what their document
	/// says and what credits them, and nothing that does not.
	#[beet_core::test]
	async fn a_page_shows_who_and_what() {
		let (mut world, root) = site("Beet Lover").await;
		page(&mut world, root, "actors/beetlover")
			.await
			.xpect_contains("<h1>Beet Lover</h1>")
			.xpect_contains("/lover.png")
			.xpect_contains(
				r#"href="https://bsky.app/profile/did:plc:xfhml5eyathkdgloyiresv4d""#,
			)
			.xpect_contains("@beetlover.beet.org")
			.xpect_contains("Ask about beets.")
			.xpect_contains(r#"href="/harvest""#)
			.xnot()
			.xpect_contains("Varieties");
	}

	/// An agent's page shows its definition as written, none of it built.
	#[beet_core::test]
	async fn an_agents_page_describes_it() {
		let (mut world, root) = site("Beet Lover").await;
		page(&mut world, root, "actors/field-hand")
			.await
			.xpect_contains("<h1>Field Hand</h1>")
			// wrapped, an instruction being as long as its author wrote it
			.xpect_contains(r#"<pre class="inline-"#)
			.xnot()
			.xpect_contains("<p>Survey the field.</p>");
		// its text, which a build that colors it leaves alone
		page_as(&mut world, root, "actors/field-hand", MediaType::Markdown)
			.await
			.xpect_contains("<Actor kind=");
	}

	/// A page credits an actor by the name their document gives, wherever the
	/// name shows, and its load set does not hold the document.
	#[beet_core::test]
	async fn a_byline_follows_a_renamed_actor() {
		for name in ["Beet Lover", "Beet Admirer"] {
			let (mut world, root) = site(name).await;
			let linked = world
				.with_state::<LinkedPackageQuery, _>(|linked| linked.get(root))
				.unwrap();
			let actor = linked
				.package()
				.files()
				.scene(&fwd_path!("actors/beetlover.md"))
				.unwrap();
			linked
				.package()
				.load_set(&fwd_path!("routes/harvest.md"))
				.unwrap()
				.scenes
				.contains(&actor.record.body)
				.xpect_false();
			page(&mut world, root, "harvest")
				.await
				// the header, its name the way to their page
				.xpect_contains(&format!(
					r#"<a href="/actors/beetlover">{}</a>"#,
					name.to_uppercase()
				))
				// the head's tags and its structured data
				.xpect_contains(&format!(
					r#"property="article:author" content="{name}""#
				))
				.xpect_contains(&format!(
					r#"{{"@type":"Person","name":"{name}"}}"#
				));
			page(&mut world, root, "rss.xml")
				.await
				.xpect_contains(&format!("<author>{name}</author>"));
			page(&mut world, root, "search-index.json")
				.await
				.xpect_contains(&format!(r#""authors":["{name}"]"#));
		}
	}

	/// A page crediting a document the package has not fails to compile, its
	/// page naming the document, as one with any missing reference does.
	#[beet_core::test]
	async fn refuses_a_missing_actor() {
		let mut world = syndication_world(None);
		let root = test_package::load_files(&mut world, &[
			(
				"main.bsx",
				r#"<Router><RoutesFolder src="routes"/></Router>"#,
			),
			(
				"routes/harvest.md",
				"+++\nauthors = [\"actors/moved.md\"]\n+++\n\nA good year.",
			),
		])
		.await;
		page(&mut world, root, "harvest")
			.await
			.xpect_contains("`actors/moved.md` names no file of the package")
			.xnot()
			.xpect_contains("A good year.");
	}
}
