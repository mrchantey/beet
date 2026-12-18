//! The chrome an article wears above its body, rendered from the page's own
//! [`DocMeta`] rather than repeated in every post.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_ui::prelude::*;

/// An article's heading block: its `<h1>`, an `AUTHOR · DATE` byline, and the
/// video the post companions, all read from the page's [`DocMeta`].
///
/// Placed in a LAYOUT (`site/templates/ArticleLayout.bsx`) rather than in each
/// post, so it applies to a whole url subtree and to nothing else, and a post is
/// its prose plus a frontmatter block. Renders nothing for a page with no
/// `created` date, or for a folder's index whatever its date
/// ([`ScenePage::is_folder_index`]), so an index page sharing the article
/// layout keeps its own hand-authored heading.
///
/// A layout builds detached from the content it wraps, so the metadata comes
/// from [`RequestContext::content`] — the seam `RouteHead` binds the document
/// `<title>` through, which terminates at the PAGE however deep the layouts
/// nest — not from an in-tree ancestor walk.
///
/// Registered by name (see [`RouterPlugin`](crate::prelude::RouterPlugin)), so a
/// BSX layout places it with `<ArticleHeader/>`.
#[template(system)]
pub fn ArticleHeader(
	stack: Res<RequestContextStack>,
	metas: Query<&DocMeta>,
	pages: Query<&ScenePage>,
) -> impl Bundle {
	let cx = stack.current();
	let header = metas
		.get(cx.content())
		.ok()
		.filter(|meta| meta.created.is_some())
		.filter(|_| {
			!pages.get(cx.route()).is_ok_and(ScenePage::is_folder_index)
		})
		.map(|meta| {
			let title = meta.title.clone().unwrap_or_default();
			let byline = article_byline(meta);
			let video = meta.video_url.clone().map(|url| {
				rsx! { <YouTubeEmbed url=url title={title.clone()}/> }
			});
			rsx! {
				<h1>{title.clone()}</h1>
				{byline}
				{video}
			}
		});
	rsx! { {header} }
}

/// The page's [`DocMeta::credit_line`], or nothing when it has none: a page
/// without one renders no empty paragraph.
///
/// Shared with [`FolderIndex`](crate::prelude::FolderIndex), whose entries wear the
/// same line, so the two cannot drift apart.
pub(crate) fn article_byline(meta: &DocMeta) -> Snippet {
	match meta.credit_line() {
		Some(line) => {
			rsx! { <p {Classes::new([classes::TEXT_EYEBROW])}>{line}</p> }
		}
		None => Snippet::from_bundle(()),
	}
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

#[cfg(all(test, feature = "compile", feature = "markdown"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A folder's index dated by its `created`, the date of its
	/// announcement, stays a listing: no article header, a `website` to a
	/// crawler and no entry in its folder's feed, while a dated post in it is
	/// all three.
	#[beet_core::test]
	async fn a_dated_folder_index_is_no_article() {
		let mut world = syndication_world(Some("https://beetmania.beet.org"));
		let page = |title: &str| {
			format!(
				"+++\ntitle = \"{title}\"\ndescription = \"all about {title}\"\ncreated = \"2025-05-01\"\n+++\n\n# {title}"
			)
		};
		let (index, post) = (page("Blog"), page("Post"));
		let root = test_package::load_files(&mut world, &[
			(
				"main.bsx",
				r#"<Router><Route path="blog" {Layout(Document("Layout.bsx"))}><RoutesFolder src="routes/blog"/><RssFeed/></Route></Router>"#,
			),
			(
				"Layout.bsx",
				"<html><RouteHead/><body><ArticleHeader/><slot/></body></html>",
			),
			("routes/blog/index.md", &index),
			("routes/blog/post.md", &post),
		])
		.await;
		let mut get = async |path: &str| {
			world
				.entity_mut(root)
				.exchange(Request::get(path).with_accept(MediaType::Html))
				.await
				.unwrap_str()
				.await
		};
		let index = get("blog").await;
		index.matches("<h1>").count().xpect_eq(1);
		index
			.as_str()
			.xpect_contains(r#"content="website""#)
			.xnot()
			.xpect_contains("article:published_time");
		let post = get("blog/post").await;
		post.matches("<h1>").count().xpect_eq(2);
		post.as_str().xpect_contains(r#"content="article""#);
		let feed = get("blog/rss.xml").await;
		feed.matches("<item>").count().xpect_eq(1);
		feed.as_str().xpect_contains("<title>Post</title>");
	}
}
