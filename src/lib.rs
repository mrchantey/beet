#![doc = include_str!("../README.md")]
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

// BeetPlugins pulls in std-only infrastructure (tracing-subscriber, package
// config), so the whole module is std-gated.
#[cfg(feature = "std")]
mod beet_plugins;
// the package store as bevy's default asset source, for a native render binary
#[cfg(all(feature = "winit", feature = "net", not(target_arch = "wasm32")))]
mod package_assets;
#[cfg(all(
	test,
	not(target_arch = "wasm32"),
	feature = "window",
	feature = "testing"
))]
mod surface_driver;
// the winit loop ending with its last window, and resting while nothing it
// shows moves
#[cfg(all(
	any(feature = "winit", feature = "window"),
	feature = "std",
	not(target_arch = "wasm32")
))]
mod winit_exit;
#[cfg(all(
	any(feature = "winit", feature = "window"),
	feature = "std",
	not(target_arch = "wasm32")
))]
mod winit_pacing;


#[cfg(feature = "action")]
pub use beet_action as action;
#[cfg(feature = "av")]
pub use beet_av as av;
#[cfg(feature = "extension")]
pub use beet_browser as browser;
pub use beet_core as core;
pub use beet_core::cross_log;
pub use beet_core::cross_log_error;
#[cfg(feature = "custom_test_frameworks")]
pub use beet_core::libtest_runner;
pub use beet_core::main;
#[cfg(any(feature = "testing", feature = "testing_embedded"))]
pub use beet_core::test;
#[cfg(feature = "testing")]
pub use beet_core::test_main;
#[cfg(feature = "testing")]
pub use beet_core::test_runner;
#[cfg(any(feature = "testing", feature = "testing_embedded"))]
pub use beet_core::testing;
#[cfg(feature = "extra")]
pub use beet_extra as extra;
#[cfg(feature = "factory")]
pub use beet_factory as factory;
#[cfg(feature = "infra")]
pub use beet_infra as infra;
#[cfg(feature = "ml")]
pub use beet_ml as ml;
#[cfg(feature = "net")]
pub use beet_net as net;
#[cfg(feature = "project")]
pub use beet_project as project;
#[cfg(any(
	feature = "router",
	feature = "router_render",
	feature = "router_embedded"
))]
pub use beet_router as router;
#[cfg(feature = "scene")]
pub use beet_scene as scene;
#[cfg(feature = "spatial")]
pub use beet_spatial as spatial;
#[cfg(feature = "thread_view")]
pub use beet_thread as thread;
#[cfg(any(feature = "ui", feature = "pixel"))]
pub use beet_ui as ui;
#[cfg(feature = "vector")]
pub use beet_vector as vector;
#[rustfmt::skip]
pub mod prelude {
	#[cfg(feature = "action")]
	pub use crate::action::prelude::*;
	#[cfg(feature = "av")]
	pub use crate::av::prelude::*;
	// `Command`: beet_net's external-process action vs bevy's `Command` trait
	// (glob'd via `core`). Prefer the action so the BSX `<Command>` tag resolves.
	// The action is native-only (it shells out a child process), gated in
	// `beet_net` as `all(feature = "std", not(target_arch = "wasm32"))`; mirror
	// that gate here so the wasm build (eg `--features web`) doesn't try to re-export
	// a `Command` the net layer never defines on wasm.
	#[cfg(all(feature = "net", feature = "std", not(target_arch = "wasm32")))]
	pub use crate::net::prelude::Command;
	#[cfg(feature = "std")]
	pub use crate::beet_plugins::*;
	#[cfg(all(
		any(feature = "winit", feature = "window"),
		feature = "std",
		not(target_arch = "wasm32")
	))]
	pub use crate::winit_exit::*;
	#[cfg(all(
		any(feature = "winit", feature = "window"),
		feature = "std",
		not(target_arch = "wasm32")
	))]
	pub use crate::winit_pacing::*;
	pub use crate::core::prelude::*;
	#[cfg(feature = "infra")]
	pub use crate::infra::prelude::*;
	// `TableStore` overlaps: `beet_net`'s store struct (json+std) vs
	// `beet_thread`'s trait. `thread_view` transitively compiles beet_net with
	// json+std, so cover it too; prefer the net store.
	#[cfg(all(
		feature = "net",
		any(all(feature = "json", feature = "std"), feature = "thread_view")
	))]
	pub use crate::net::prelude::TableStore;
	#[cfg(feature = "net")]
	pub use crate::net::prelude::*;
	// `Button`: with `ui` but not `template`, both `core` and `ui` glob bevy's
	// marker, so an explicit re-export disambiguates. The `template` case is
	// covered by the widget re-export further down.
	#[cfg(all(feature = "ui", not(feature = "template")))]
	pub use crate::ui::prelude::Button;
	#[cfg(any(feature = "ui", feature = "pixel"))]
	pub use crate::ui::prelude::*;
	#[cfg(feature = "vector")]
	pub use crate::vector::prelude::*;
	#[cfg(feature = "extension")]
	pub use crate::browser::prelude::*;
	#[cfg(any(
		feature = "router",
		feature = "router_render",
		feature = "router_embedded"
	))]
	pub use crate::router::prelude::*;
	pub use beet_core::value;
	#[cfg(feature = "scene")]
	pub use crate::scene::prelude::*;
	#[cfg(feature = "thread_view")]
	pub use crate::thread::prelude::*;
	#[cfg(feature = "extra")]
	pub use crate::extra::prelude::*;
	#[cfg(feature = "factory")]
	pub use crate::factory::prelude::*;
	#[cfg(feature = "project")]
	pub use crate::project::prelude::*;
	#[cfg(feature = "ml")]
	pub use crate::ml::prelude::*;
	#[cfg(feature = "spatial")]
	pub use crate::spatial::prelude::*;
	cfg_if! {
		// re-exports to disambiguate bevy ui
		// overlaps here are a feature not a bug,
		// we're aligned on layout design patterns, and not dependent on
		// the bevy_ui pixel rendering specificities
		if #[cfg(feature = "ui")]{
			pub use beet_core::prelude::Transform;
			pub use crate::ui::prelude::Reset;
			// ui's `Header`/`Table` types overlap with `beet_net`'s `Header` trait
			// and `Table` store (same namespace, glob-imported); an explicit
			// re-export resolves the overlap in favour of the ui types.
			pub use crate::ui::prelude::Header;
			pub use crate::ui::prelude::Table;
			pub use crate::ui::prelude::style::*;
			pub use crate::ui::prelude::style::Display;
			pub use crate::ui::prelude::style::JustifyContent;
			pub use crate::ui::prelude::style::FontWeight;
			pub use crate::ui::prelude::style::FontStyle;
			pub use crate::ui::prelude::style::AlignSelf;
			pub use crate::ui::prelude::style::AlignItems;
			pub use crate::ui::prelude::style::AlignContent;
			pub use crate::ui::prelude::style::Visibility;
			pub use crate::ui::prelude::style::FlexWrap;
			pub use crate::ui::prelude::style::Overflow;
			// bevy's flat picking events share these names under `bevy/default`
			pub use crate::ui::prelude::Pointer;
			pub use crate::ui::prelude::PointerOut;
			pub use crate::ui::prelude::PointerOver;
			pub use crate::ui::prelude::ScrollPosition;
		}
	}
	cfg_if! {
		// widgets live behind beet_ui's `template` feature
		if #[cfg(feature = "template")]{
			pub use crate::ui::prelude::Button;
			pub use crate::ui::prelude::SidebarNode;
		}
	}
}

pub mod exports {
	pub use crate::core::exports::*;
	#[cfg(feature = "action")]
	#[allow(unused)]
	pub use beet_action::exports::*;
	#[cfg(feature = "net")]
	#[allow(unused)]
	pub use beet_net::exports::*;
	#[cfg(any(feature = "ui", feature = "pixel"))]
	#[allow(unused)]
	pub use beet_ui::exports::*;
	pub use bevy;
}
#[cfg(test)]
mod test {
	#[test]
	fn compiles() {}
}
