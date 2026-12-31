//! The opening a page's body wears above its prose, rendered from its own
//! [`DocMeta`] as its [`FrontmatterBody`] names, rather than repeated by hand.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// A page's opening: its `<h1>`, an `AUTHOR · DATE` byline, its description,
/// its video and its image, each field its [`FrontmatterBody`] declares, read
/// from the page's [`DocMeta`].
///
/// The declaration is the page's own, else its nearest route's, so a route
/// declares it for its whole url subtree, ie the blog's articles, and a page
/// overrides it. A folder's index ([`ScenePage::is_folder_index`]) takes
/// nothing from a route, since it is a listing rather than an article. A page
/// neither reaches opens with the header's own `body`, so a layout names one
/// where a folder's index is a page like any other, ie an issue holding the
/// issues beneath it:
///
/// ```bsx
/// <FrontmatterHeader body=FrontmatterBody{title: true}/>
/// ```
///
/// Placed in a LAYOUT (`site/templates/Layout.bsx`) rather than in each page.
/// A layout builds detached from the content it wraps, so the metadata comes
/// from [`RequestContext::content`], the seam `RouteHead` binds the document
/// `<title>` through, which terminates at the PAGE however deep the layouts
/// nest, and the route's declaration from [`RequestContext::route`]'s lineage.
///
/// Registered by name (see [`RouterPlugin`](crate::prelude::RouterPlugin)), so a
/// BSX layout places it with `<FrontmatterHeader/>`.
#[template(system)]
pub fn FrontmatterHeader(
	/// What a page opens with where neither it nor its route declares, nothing
	/// where unset.
	#[prop]
	body: Option<FrontmatterBody>,
	stack: Res<RequestContextStack>,
	metas: Query<&DocMeta>,
	bodies: Query<&FrontmatterBody>,
	routes: AncestorQuery<&FrontmatterBody>,
	pages: Query<&ScenePage>,
	actors: ActorQuery,
	documents: DocumentPages,
) -> Result<impl Bundle> {
	let cx = stack.current()?;
	let is_index = pages.get(cx.route()).is_ok_and(ScenePage::is_folder_index);
	let body = bodies.get(cx.content()).ok().copied().or_else(|| {
		routes
			.get(cx.route())
			.ok()
			.copied()
			.filter(|_| !is_index)
			.or(body)
	});
	let header = body
		.zip(metas.get(cx.content()).ok())
		.map(|(body, meta)| {
			frontmatter_header(
				body,
				meta,
				&actors.credits(cx.route(), meta)?,
				&documents.pages(cx.router()),
			)
			.xok::<BevyError>()
		})
		.transpose()?;
	rsx! { {header} }.xok()
}

/// The fields of `meta` that `body` declares, its byline from `credits`, in
/// [`FrontmatterBody`]'s order, a field the page leaves unset rendering
/// nothing.
fn frontmatter_header(
	body: FrontmatterBody,
	meta: &DocMeta,
	credits: &Credits,
	served: &HashMap<FwdPath, DocumentPage>,
) -> Snippet {
	let title = meta.title.clone().unwrap_or_default();
	let heading = (body.title && meta.title.is_some())
		.then(|| rsx! { <h1>{title.clone()}</h1> });
	let byline = body
		.byline
		.then(|| article_byline(credits, meta.created, served));
	let description = body
		.description
		.then(|| meta.description.clone())
		.flatten()
		.map(|description| rsx! { <p>{description}</p> });
	let video = body
		.video
		.then(|| meta.video_url.clone())
		.flatten()
		.map(|url| rsx! { <YouTubeEmbed url=url title={title.clone()}/> });
	let image =
		body.image.then(|| meta.image_url.clone()).flatten().map(
			|url| rsx! { <img src={url.to_string()} alt={title.clone()}/> },
		);
	rsx! {
		{heading}
		{byline}
		{description}
		{video}
		{image}
	}
}

/// A page's [`Credits::line`], each author linked to their own page where
/// `served` holds one, or nothing when it has none: a page without one renders
/// no empty paragraph.
///
/// Shared with [`FolderIndex`](crate::prelude::FolderIndex), whose entries wear the
/// same line, so the two cannot drift apart.
pub(crate) fn article_byline(
	credits: &Credits,
	created: Option<PrecisionDate>,
	served: &HashMap<FwdPath, DocumentPage>,
) -> Snippet {
	// each author with a page a link, what is between two of them text
	let mut parts = Vec::new();
	let mut rest = String::new();
	for (index, name) in credits.names().into_iter().enumerate() {
		let name = name.to_uppercase();
		if index > 0 {
			rest.push_str(Credits::BETWEEN_NAMES);
		}
		// the names are the authors' first, in order
		match credits
			.authors
			.get(index)
			.and_then(|author| served.get(&author.path))
		{
			Some(page) => {
				let before = core::mem::take(&mut rest);
				let href = page.url();
				parts.push(rsx! { {before}<a href=href>{name}</a> });
			}
			None => rest.push_str(&name),
		}
	}
	if let Some(created) = created {
		if !credits.names().is_empty() {
			rest.push_str(Credits::BEFORE_DATE);
		}
		rest.push_str(&created.format_long().to_uppercase());
	}
	if parts.is_empty() && rest.is_empty() {
		return Snippet::from_bundle(());
	}
	rsx! { <p {Classes::new([classes::TEXT_EYEBROW])}>{parts}{rest}</p> }
}

/// A YouTube video as its player iframe, named by the WATCH url a page's
/// `video_url` carries, since that is the url a human shares.
///
/// The watch url rides along as `alt-src`, so a surface that cannot host an
/// iframe still has the link. A url that names no YouTube video renders nothing
/// rather than an iframe pointing at itself.
///
/// Registered by name (see [`RouterPlugin`](crate::prelude::RouterPlugin)), so a
/// page places it with `<YouTubeEmbed url=".." title=".."/>`.
#[template]
pub fn YouTubeEmbed(
	/// The video's watch url, eg `https://youtu.be/7koepBSRoUI`.
	#[prop]
	url: Url,
	/// The iframe's accessible title.
	#[prop(default)]
	title: String,
) -> impl Bundle {
	let embed = DocMeta::youtube_id(&url)
		.map(|id| format!("https://www.youtube.com/embed/{id}"));
	let url = url.to_string();
	rsx! {
		{embed.map(|embed| rsx!{
			<iframe
				src={embed}
				alt-src={url.clone()}
				title={title.clone()}
				frameborder="0"
				allow="accelerometer; autoplay; clipboard-write; encrypted-media; gyroscope; picture-in-picture; web-share"
				referrerpolicy="strict-origin-when-cross-origin"
				allowfullscreen></iframe>
		})}
	}
}

/// The player is YouTube's own page.
impl ReachesHosts for YouTubeEmbed {
	fn hosts(&self) -> ReachedHosts {
		ReachedHosts::Named(AllowedHosts::new([AllowedHost::new(
			"www.youtube.com",
		)]))
	}
}

/// The picture and video are the ones its page's frontmatter names.
impl ReachesHosts for FrontmatterHeader {
	fn hosts(&self) -> ReachedHosts { ReachedHosts::Any }
}

#[cfg(all(test, feature = "compile", feature = "markdown"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// The blog route declaring an article's opening, `main.bsx` for
	/// `files`, each page under `routes/blog/`.
	async fn blog(files: &[(&str, &str)]) -> (World, Entity) {
		let mut world = syndication_world(Some("https://beetmania.beet.org"));
		let mut all = vec![
			(
				"main.bsx",
				r#"<Router><Route path="blog" {Layout(Document("Layout.bsx"))} {FrontmatterBody{title: true, byline: true, video: true}}><RoutesFolder src="routes/blog"/><RssFeed/></Route></Router>"#,
			),
			(
				"Layout.bsx",
				"<html><RouteHead/><body><FrontmatterHeader/><slot/></body></html>",
			),
			BEET_LOVER,
		];
		all.extend_from_slice(files);
		let root = test_package::load_files(&mut world, &all).await;
		(world, root)
	}

	async fn get(world: &mut World, root: Entity, path: &str) -> String {
		world
			.entity_mut(root)
			.exchange(Request::get(path).with_accept(MediaType::Html))
			.await
			.unwrap_str()
			.await
	}

	fn page(title: &str, extra: &str) -> String {
		format!(
			"+++\ntitle = \"{title}\"\ndescription = \"all about {title}\"\ncreated = \"2025-05-01\"\nauthors = [\"actors/beetlover.md\"]\n{extra}+++\n\nThe body."
		)
	}

	/// A folder's index dated by its `created`, the date of its
	/// announcement, stays a listing: no opening from its route, a `website`
	/// to a crawler and no entry in its folder's feed, while a dated post in it
	/// is all three.
	#[beet_core::test]
	async fn a_dated_folder_index_is_no_article() {
		let (index, post) = (page("Blog", ""), page("Post", ""));
		let (mut world, root) = blog(&[
			("routes/blog/index.md", &index),
			("routes/blog/post.md", &post),
		])
		.await;
		let index = get(&mut world, root, "blog").await;
		index.matches("<h1>").count().xpect_eq(0);
		index
			.as_str()
			.xpect_contains(r#"content="website""#)
			.xnot()
			.xpect_contains("article:published_time");
		let post = get(&mut world, root, "blog/post").await;
		post.matches("<h1>Post</h1>").count().xpect_eq(1);
		post.as_str()
			.xpect_contains("BEET LOVER")
			.xpect_contains(r#"content="article""#)
			.xnot()
			.xpect_contains("<p>all about Post</p>");
		let feed = get(&mut world, root, "blog/rss.xml").await;
		feed.matches("<item>").count().xpect_eq(1);
		feed.as_str().xpect_contains("<title>Post</title>");
	}

	/// Each author with a page links to their own, though one's name is the
	/// start of another's, and what stands between the names links nowhere.
	#[beet_core::test]
	async fn links_each_author_to_their_own_page() {
		let actor = |name: &str| {
			format!(
				"+++\ntitle = \"{name}\"\n[Actor]\nkind = \"person\"\n+++\n"
			)
		};
		let (annette, ann, bo) = (actor("Annette"), actor("Ann"), actor("Bo"));
		let post = page("Post", "byline = \"Ann\"\n").replace(
			"\"actors/beetlover.md\"",
			"\"actors/bo.md\", \"routes/blog/annette.md\", \"routes/blog/ann.md\"",
		);
		let (mut world, root) = blog(&[
			("actors/bo.md", &bo),
			("routes/blog/annette.md", &annette),
			("routes/blog/ann.md", &ann),
			("routes/blog/post.md", &post),
		])
		.await;
		get(&mut world, root, "blog/post").await.xpect_contains(
			"BO, <a href=\"/blog/annette\">ANNETTE</a>, \
			<a href=\"/blog/ann\">ANN</a>, ANN &middot; 1 MAY 2025</p>",
		);
	}

	/// A page's own declaration replaces its route's whole: a field the page
	/// leaves out renders nothing, though its route declares it.
	#[beet_core::test]
	async fn a_page_declaration_replaces_its_routes() {
		let post = page("Post", "\n[FrontmatterBody]\ndescription = true\n");
		let (mut world, root) = blog(&[("routes/blog/post.md", &post)]).await;
		get(&mut world, root, "blog/post")
			.await
			.xpect_contains("<p>all about Post</p>")
			.xnot()
			.xpect_contains("<h1>")
			.xnot()
			.xpect_contains("BEET LOVER");
	}

	/// A folder's index opens with what it declares itself, its title and
	/// description standing in for a hand-written heading.
	#[beet_core::test]
	async fn a_folder_index_opens_with_its_own() {
		let index = page(
			"Blog",
			"\n[FrontmatterBody]\ntitle = true\ndescription = true\n",
		);
		let (mut world, root) = blog(&[("routes/blog/index.md", &index)]).await;
		get(&mut world, root, "blog")
			.await
			.xpect_contains("<h1>Blog</h1>")
			.xpect_contains("<p>all about Blog</p>")
			.xnot()
			.xpect_contains("BEET LOVER");
	}

	/// A header naming its own body opens a folder's index as any other page,
	/// and gives way to what a page declares.
	#[beet_core::test]
	async fn a_layout_opens_every_page_beneath_it() {
		let (contest, taste) = (page("Contest", ""), page("Taste", ""));
		let own = page("Rules", "\n[FrontmatterBody]\ndescription = true\n");
		let (mut world, root) = laid_out(
			"<FrontmatterHeader body=FrontmatterBody{title: true}/>",
			&[
				("routes/index.md", &contest),
				("routes/judging/taste.md", &taste),
				("routes/rules.md", &own),
			],
		)
		.await;
		get(&mut world, root, "")
			.await
			.xpect_contains("<h1>Contest</h1>");
		get(&mut world, root, "judging/taste")
			.await
			.xpect_contains("<h1>Taste</h1>");
		get(&mut world, root, "rules")
			.await
			.xpect_contains("<p>all about Rules</p>")
			.xnot()
			.xpect_contains("<h1>");
	}

	/// A page no declaration reaches opens with nothing.
	#[beet_core::test]
	async fn an_undeclared_page_opens_with_nothing() {
		let post = page("Post", "");
		let (mut world, root) =
			laid_out("<FrontmatterHeader/>", &[("routes/post.md", &post)])
				.await;
		get(&mut world, root, "post")
			.await
			.xpect_contains("The body.")
			.xnot()
			.xpect_contains("<h1>");
	}

	/// A site of `files` whose one layout opens each page with `header`, no
	/// route declaring a body.
	async fn laid_out(header: &str, files: &[(&str, &str)]) -> (World, Entity) {
		let mut world = syndication_world(Some("https://beetmania.beet.org"));
		let layout =
			format!("<html><RouteHead/><body>{header}<slot/></body></html>");
		let mut files = files.to_vec();
		files.extend([
			(
				"main.bsx",
				r#"<Router {Layout(Document("Layout.bsx"))}><RoutesFolder src="routes"/></Router>"#,
			),
			("Layout.bsx", layout.as_str()),
			BEET_LOVER,
		]);
		let root = test_package::load_files(&mut world, &files).await;
		(world, root)
	}
}
