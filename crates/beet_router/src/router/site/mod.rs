//! The page chrome a route renders through: the layout middleware, the page
//! shell, the nav rail and index, the help/404 pages, and the article header.
//!
//! std-only throughout: every module here builds on the `beet_ui` scene
//! pipeline.

// `<AnimatedSvgDerivation/>`: a document's picture written as an animated
// svg
#[cfg(feature = "vector")]
mod animated_svg_derivation;
// `<AudioMixDerivation/>`: a document's sound written as Ogg Opus beside its
// cues, native only since libopus is
#[cfg(all(feature = "vector_audio", not(target_arch = "wasm32")))]
mod audio_mix_derivation;
// an actor's page (`<ActorProfile/>`, `<ActorDocuments/>`)
#[cfg(feature = "std")]
mod actor_page;
#[cfg(feature = "std")]
mod page_shell;
// `<SpeechDerivation/>` and `<ToneDerivation/>`: a spoken line and its cue,
// and a short tone, each written as a wav
#[cfg(feature = "vector_audio")]
mod speech_derivation;
#[cfg(feature = "vector_audio")]
mod tone_derivation;
// the frontmatter a page opens with (`<FrontmatterHeader/>`, `<YouTubeEmbed/>`),
// placed by a layout. std-only: it renders through the beet_ui widget layer.
#[cfg(feature = "std")]
mod frontmatter_header;
// the browser half of server islands: vendored fixi, beet's adapter and the
// managed control options it reads
#[cfg(feature = "std")]
mod cli_help;
#[cfg(feature = "std")]
mod fixi;
#[cfg(feature = "std")]
mod help;
// `<IconSet/>`: the icons a browser and a PWA ask for, derived from one image
#[cfg(feature = "std")]
mod icon_set;
#[cfg(feature = "std")]
mod layout;
#[cfg(feature = "std")]
mod page_classes;
// a form generated from a route's inputs, invoking it on submission
#[cfg(feature = "std")]
mod folder_index;
#[cfg(feature = "std")]
mod route_form;
#[cfg(feature = "std")]
mod sidebar;
// `<ScriptDerivation/>`: files a script derives from resources of the world
#[cfg(all(feature = "std", feature = "scripting"))]
mod script_derivation;
// `<ServerIsland>`: a region of a page rendered live, and `<ServerIslands/>`,
// the route answering each one
#[cfg(feature = "std")]
mod server_island;
// `<SocialCards/>`: a link preview drawn for every page, on the icon set's
// image toolchain
#[cfg(feature = "std")]
mod social_cards;
// the machine-readable faces of a site (`robots.txt`, `sitemap.xml`, `rss.xml`,
// `search-index.json`): ordinary static routes over the `RouteTree`.
#[cfg(feature = "std")]
mod syndication;
// `<ServeRuntimes>`: the browser runtimes a page boots, at `/runtime`
#[cfg(feature = "std")]
mod serve_runtimes;
// the document a page runs its scripts in, as every router answers it
#[cfg(test)]
mod script_sandbox_test;
// `<ServiceWorker>` and `<ServiceWorkerScript>`: a page load answered
// local first by a runtime in the origin's service worker
#[cfg(feature = "std")]
mod service_worker;
// what a site answers and derives beyond its pages, turned on by `site`
#[cfg(feature = "site")]
mod site_plugin;
// what a layout, or a thread route, names: a document or a rust template
#[cfg(feature = "std")]
mod template_source;
// the browser-wasm page template `<Wasm>`: serve-side, building a page that
// boots a wasm `beet` binary with the launch it names. A plain synchronous
// template, so it renders inside a route's content (std-gated like the rest of
// the render pipeline).
#[cfg(feature = "std")]
mod wasm;
// a site's page-load count: the control announcing a load and the count a
// page shows, a counter of the package's records
// `<VideoDerivation/>`: a document's timeline exported as an mp4, native
// only since `ffmpeg` encodes it
#[cfg(all(feature = "vector_video", not(target_arch = "wasm32")))]
mod video_derivation;
#[cfg(all(feature = "site", feature = "json", feature = "scene"))]
mod visits;

#[cfg(feature = "std")]
pub use actor_page::*;
#[cfg(feature = "vector")]
pub use animated_svg_derivation::*;
#[cfg(all(feature = "vector_audio", not(target_arch = "wasm32")))]
pub use audio_mix_derivation::*;
#[cfg(feature = "std")]
pub(crate) use cli_help::*;
#[cfg(feature = "std")]
pub use fixi::*;
#[cfg(feature = "std")]
pub use folder_index::*;
#[cfg(feature = "std")]
pub use frontmatter_header::*;
#[cfg(feature = "std")]
pub use help::*;
#[cfg(feature = "std")]
pub use icon_set::*;
#[cfg(feature = "std")]
pub use layout::*;
#[cfg(feature = "std")]
pub use page_classes::*;
#[cfg(feature = "std")]
pub use page_shell::*;
#[cfg(feature = "std")]
pub use route_form::*;
#[cfg(all(feature = "std", feature = "scripting"))]
pub use script_derivation::*;
#[cfg(feature = "std")]
pub use serve_runtimes::*;
#[cfg(feature = "std")]
pub use server_island::*;
#[cfg(feature = "std")]
pub use service_worker::*;
#[cfg(feature = "std")]
pub use sidebar::*;
#[cfg(feature = "site")]
pub use site_plugin::*;
#[cfg(feature = "std")]
pub use social_cards::*;
#[cfg(feature = "vector_audio")]
pub use speech_derivation::*;
#[cfg(feature = "std")]
pub use syndication::*;
#[cfg(feature = "std")]
pub use template_source::*;
#[cfg(feature = "vector_audio")]
pub use tone_derivation::*;
#[cfg(all(feature = "vector_video", not(target_arch = "wasm32")))]
pub use video_derivation::*;
#[cfg(all(feature = "site", feature = "json", feature = "scene"))]
pub use visits::*;
#[cfg(feature = "std")]
pub use wasm::*;
