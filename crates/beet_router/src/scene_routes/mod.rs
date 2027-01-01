//! Scene routes — routes that return a renderable entity tree (a scene) rather
//! than serialized data.
//!
//! A regular `exchange_route` returns an `IntoResponseWithRequestParts` (JSON, a redirect,
//! bytes) already in final form. A *scene route* instead yields the [`Entity`]
//! root of a tree (an rsx/markdown/parsed document, a behavior tree, …)
//! carrying a [`PageRoot`]. [`LivePage::prepare`] runs its render middleware
//! (the layouts) and resolves the `--root` cascade ([`RenderRoot`]) into a
//! [`LivePage`], which renders through the `DocRenderers` registry as the
//! request's `Accept` negotiates (HTML, markdown, charcell, …) or as a caller
//! names, and is then released, its [`DespawnAfterRender`] entities despawned.
//!
//! Handlers produce a content [`Bundle`]; the [`render_action`] constructors
//! build a complete route from a path + handler:
//! [`render_action::fixed_func_route`] (static, per request), and
//! [`render_action::pure_route`] / [`render_action::async_route`] /
//! [`render_action::system_route`] (per handler kind). [`ScenePage`] activates
//! a package document's scene per request, one per page a [`RoutesFolder`]
//! serves. [`PrefabPage`] clones a route's `<template>` per request. [`FixedPage`] is the persistent
//! exception: its route entity *is* the render root, so one live tree serves
//! every request.

// a site's user signed in to their own account from its pages
#[cfg(feature = "atproto")]
mod atproto_sign_in;
#[cfg(feature = "atproto")]
pub use atproto_sign_in::*;
mod page_root;
pub use page_root::*;
// a built page held alive between its build and its renders
mod live_page;
pub use live_page::*;
// a forwarded url space's pages rooted under where it is served
mod url_mount;
pub use url_mount::*;
#[cfg(feature = "json")]
mod caller_access;
#[cfg(feature = "json")]
pub use caller_access::*;
// each server island on a page resolved as its preparation's caller asks
mod island_step;
pub use island_step::IslandFallbacks;
pub(crate) use island_step::*;
// a router's pages rendered once, in process, as a review reads them
mod page_render;
pub use page_render::*;
// one document of a package rendered once, in process
mod document_render;
pub use document_render::*;
// a package document served as a page, its scene activated per request
mod scene_page;
pub use scene_page::*;
mod document_links;
pub use document_links::*;
// what a page activated per request does when its package reloads
mod page_reload;
pub(crate) use page_reload::*;
// any document in the store a request names, parsed per request and rendered
// as the request accepts
mod document_view;
pub use document_view::*;
// an answer that is both a scene and its data, rendered or serialized as the
// request accepts
#[cfg(feature = "serde")]
mod data_page;
#[cfg(feature = "serde")]
pub use data_page::*;
// the persistent counterpart of the per-request page routes: one live tree,
// served request after request.
mod fixed_page;
pub use fixed_page::*;
// a document's fields opted in as the inputs of the route rendering it
mod request_props_plugin;
pub use request_props_plugin::*;
// a route's `<template>` cloned per request, a page each surface has its own of
mod prefab_page;
#[cfg(test)]
pub(crate) use prefab_page::test_fixtures as prefab_fixtures;
pub use prefab_page::*;
pub mod render_action;
// the `--root` render param and the cascade it resolves through
mod render_root;
pub use render_root::*;
// the media a request names a policy for, fetched onto the tree before it
// renders
mod media_resolve;
#[cfg(test)]
pub(crate) use media_resolve::test_fixtures::*;
pub use media_resolve::*;
mod route_query;
pub use route_query::*;
// `RoutesFolder`, a folder's pages read off the package record's metadata
mod routes_folder;
pub use routes_folder::*;
// `ServePackage`, the package a page's tab boots, over `ServeBlobs`
mod serve_package;
pub use serve_package::*;
// a route run inside its package's tables, and the handler a host runs it with
mod partition_action;
pub use partition_action::*;
// the partition actions every host is tested with, a Worker's included
#[cfg(all(any(test, feature = "testing"), feature = "background"))]
pub mod callback_test;
#[cfg(any(test, feature = "testing"))]
pub mod partition_test;
// the table wire protocol over a mounted route, the table twin of `ServeBlobs`
#[cfg(feature = "json")]
mod serve_tables;
#[cfg(feature = "json")]
pub use serve_tables::*;
// `ProveCaller`: who calls a route, for the route to answer by
#[cfg(all(feature = "json", feature = "scene"))]
mod prove_caller;
#[cfg(all(feature = "json", feature = "scene"))]
pub use prove_caller::*;
// a package's own records served to its visitors, each change checked
// against its collection's grants
#[cfg(all(feature = "json", feature = "scene"))]
mod serve_records;
#[cfg(all(feature = "json", feature = "scene"))]
pub use serve_records::*;
// who may start something of the machine's own over a route
// what its runtime does for them while their devices are off
#[cfg(all(feature = "background", feature = "scene"))]
mod serve_background;
#[cfg(all(feature = "background", feature = "scene"))]
pub use serve_background::*;
// a shell kept running by the runtime, opened, read and worked by its owner
#[cfg(all(feature = "std", feature = "json"))]
mod opened_to;
#[cfg(all(feature = "std", feature = "json"))]
pub use opened_to::*;
// and the page it is shown on
mod keyed_page;
pub use keyed_page::*;
// a shell kept running by the runtime, opened, read and worked by its owner
#[cfg(feature = "shell")]
mod shell;
#[cfg(feature = "shell")]
pub use shell::*;
// and the same shells reached from a browser
#[cfg(feature = "shell")]
mod shell_attach;
#[cfg(feature = "shell")]
pub use shell_attach::*;
// the verbs of whoever runs a runtime keeping records for those that ask
#[cfg(all(feature = "json", feature = "scene"))]
mod host_verbs;
#[cfg(all(feature = "json", feature = "scene"))]
pub use host_verbs::*;
// the verbs copying a partition between table stores, comparing two, and
// exporting one to a file
#[cfg(feature = "json")]
mod table_verbs;
#[cfg(feature = "json")]
pub use table_verbs::*;
// the pages of a PDS, where a person signs in and begins an account
#[cfg(feature = "pds_host")]
mod pds_pages;
#[cfg(feature = "pds_host")]
pub use pds_pages::*;
// a PDS declared in a document, served over a real server
#[cfg(all(
	test,
	feature = "testing",
	feature = "http",
	feature = "pds_host",
	feature = "sqlite",
	not(target_arch = "wasm32")
))]
mod serve_pds;
// its accounts' records kept by a package's runtime
#[cfg(all(
	test,
	feature = "testing",
	feature = "http",
	feature = "pds_host",
	feature = "sqlite",
	feature = "compile",
	feature = "background",
	feature = "records",
	not(target_arch = "wasm32")
))]
mod runtime_records_test;
// the package's own records changed by one of its users and shown to another
#[cfg(all(
	test,
	feature = "testing",
	feature = "http",
	feature = "pds_host",
	feature = "sqlite",
	feature = "compile",
	feature = "background",
	feature = "client_io",
	not(target_arch = "wasm32")
))]
mod others_changes_test;
// and never on a page to one who may not
#[cfg(all(
	test,
	feature = "json",
	feature = "compile",
	not(target_arch = "wasm32")
))]
mod page_readers_test;
// and among servers beet did not write
#[cfg(all(
	test,
	feature = "testing",
	feature = "http",
	feature = "pds_host",
	feature = "sqlite",
	feature = "compile",
	not(target_arch = "wasm32")
))]
mod pds_peers;
// and served from a Worker
#[cfg(all(
	test,
	feature = "testing",
	feature = "http",
	feature = "pds_host",
	feature = "sqlite",
	feature = "compile",
	not(target_arch = "wasm32")
))]
mod pds_worker;
