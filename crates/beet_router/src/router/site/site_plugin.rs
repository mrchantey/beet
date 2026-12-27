use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
#[cfg(feature = "json")]
use beet_net::prelude::*;
#[cfg(feature = "shell")]
use beet_ui::prelude::*;

/// What a site answers and derives beyond its pages: its feeds, search index
/// and social cards, its tables, records and analytics, and the files written
/// as it builds. A runtime showing a page needs none of it unless a document
/// names it, so it is a feature of its own.
#[derive(Default)]
pub struct SitePlugin;

impl Plugin for SitePlugin {
	fn build(&self, app: &mut App) {
		// the table wire protocol over a route (`<Route path="tables"
		// {ServeTables}/>`), the table twin of `ServeBlobs`
		#[cfg(feature = "json")]
		app.register_type::<ServeTables>()
			.register_type::<RequireRuntimeKey>()
			// a partition moved between table stores and proved moved
			.register_type::<CopyTables>()
			.register_type::<VerifyTables>()
			.register_type::<VerifyStores>()
			.register_type::<ExportTables>();
		// the table conformance suite through a deployed stage's mount
		#[cfg(all(feature = "json", feature = "testing"))]
		app.register_type::<TableConformance>();
		// the runtime's own shell, opened by whom its entry says (`<Shell/>`),
		// and what it runs in and is shown by (`<PtyView/>`)
		#[cfg(feature = "shell")]
		app.install_types::<(PtyViewPlugin, Shell)>();
		// held by a runtime of their own, which outlives those showing it
		#[cfg(all(feature = "shell", unix))]
		app.install_types::<PtyHolderPlugin>();
		// a package's own records served to its visitors (`<ServeRecords/>`)
		#[cfg(all(feature = "json", feature = "scene"))]
		app.install_types::<ServeRecords>()
			.register_type::<ListAccounts>()
			.register_type::<ExportAccount>()
			.register_type::<SuspendAccount>()
			.register_type::<ResumeAccount>()
			.register_type::<PlanAccount>()
			.register_type::<EndAccount>();
		#[cfg(feature = "background")]
		app.install_types::<ServeBackground>()
			.register_type::<CopyAccountRecords>();
		// the signed purge of a Worker's cache (`<PurgeCache path=".."/>`)
		#[cfg(feature = "json")]
		app.install_types::<PurgeCache>()
			.register_type::<PurgeCacheHandler>();
		app.install_types::<(
			// the pictures each page's preview shows
			SocialCards,
			// the machine-readable faces of a site, each an opt-in static
			// route scoped by where it is declared
			Robots,
			Sitemap,
			RssFeed,
			// the standard blob-store agent toolset, for agent scenes (eg a
			// thread's `<StoreToolset/>`); the store itself is mounted with a
			// plain `{FsStore{path:..}}`.
			StoreToolset,
		)>()
		// what a page grants its scripts, the document it runs them in and where
		// that is served: a server with no engine says all three
		.register_type::<ScriptConfig>()
		.register_type::<ScriptSandbox>()
		.install_types::<ServeScriptSandbox>()
		// the runtime's own state at `/status`, html for a person and json
		// for a probe, opted into like any other route
		.register_type::<Status>()
		// each account's home package at `/@<handle>`, a route of the
		// host's (`<ServeHandles/>`)
		.register_type::<ServeHandles>()
		// any document in the store a request names, rendered as it
		// accepts (`{DocumentView}`, `view docs/plan.docx`)
		.register_type::<DocumentView>();
		// the search index is a json document, and the analytics beacon at
		// `/analytics` is opted into beside the middleware recording page views
		#[cfg(feature = "json")]
		app.install_types::<SearchIndex>()
			.register_type::<AnalyticsBeacon>();
		// files a script derives from resources, ie the logo svgs
		#[cfg(feature = "scripting")]
		app.register_type::<ScriptDerivation>();
		// a document's picture written as an animated svg
		#[cfg(feature = "vector")]
		app.register_type::<AnimatedSvgDerivation>();
		// a spoken line and its cue, and a short tone, each a wav
		#[cfg(feature = "vector_audio")]
		app.register_type::<SpeechDerivation>()
			.register_type::<ToneDerivation>();
		// a document's sound and its cues, the files a static player plays
		#[cfg(all(feature = "vector_audio", not(target_arch = "wasm32")))]
		app.register_type::<AudioMixDerivation>();
		// a document's timeline exported as an mp4
		#[cfg(all(feature = "vector_video", not(target_arch = "wasm32")))]
		app.register_type::<VideoDerivation>();

		// cross-transport analytics: the request-middleware type is serde/std,
		// registered so `<AnalyticsMiddleware/>` can author it. The storage +
		// persistence observer need the json store surface, and are inert until
		// an `<AnalyticsConfig/>` is spawned, so nothing records until a site
		// opts in with that on-switch.
		app.register_type::<AnalyticsMiddleware>();
		// a site's standard.site declaration, the folder declaration it
		// finds its publications by, its index and the well-known routes
		// it serves
		#[cfg(feature = "dag_cbor")]
		app.install_types::<StandardSite>();
		// an article's comments and the link to reply, registered with
		// the records so a build without `atproto` fails the comments
		// island over to its fallback rather than swapping in nothing
		#[cfg(feature = "dag_cbor")]
		app.install_types::<(StandardSiteComments, StandardSiteReplyLink)>()
			.register_type_data::<StandardSiteComments, ReflectReachesHosts>();
		// the publish sequence's steps, which write to a public repo and fetch
		// the live site; the route declaring them is gated on the same
		// feature, so no build loads them inert
		#[cfg(feature = "atproto")]
		app.register_type::<StandardSitePublish>()
			.register_type::<StandardSiteAnnounce>()
			.register_type::<StandardSiteIndexWrite>()
			.register_type::<StandardSiteProbe>();
		// the optional standard site `content` formats, Leaflet today
		#[cfg(feature = "standard_site_extra")]
		app.install((LeafletRenderer, LeafletParser::all()));
		#[cfg(feature = "json")]
		app.add_plugins(analytics_plugin);
		// a site's page-load count: each live terminal recording its own,
		// the control a layout mounts and the count a page shows
		#[cfg(all(feature = "json", feature = "scene"))]
		app.add_observer(record_terminal_load)
			.install_types::<(VisitRecorder, VisitCount)>();
	}
}
