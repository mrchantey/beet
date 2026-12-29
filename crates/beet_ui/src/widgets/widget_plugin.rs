//! The one central widget installation: every widget registered by short type
//! path, plus the systems and rules the widget set needs to run.
use super::browser::*;
use super::chrome::*;
use super::controls::*;
use super::debug::*;
use super::icon::Icon;
use super::schema_ui::*;
use super::toast::ToastPlugin;
use super::user_account_control::*;
use crate::prelude::RuleSet;
use beet_core::prelude::*;

/// Registers the widgets this build holds by short type path, so a
/// name-resolved tag (eg a BSX `<Head/>` or a serialized scene) builds its
/// widget: the ones every document may use, then each family with its feature.
/// Added by [`BsxDefaultsPlugin`](crate::prelude::BsxDefaultsPlugin).
pub(crate) fn widget_plugin(app: &mut App) {
	app.install_types::<(CorePlugin, SceneWidgetHost)>();
	app.init_resource::<DefIds>();
	app.world_mut()
		.resource_mut::<DefIds>()
		.declare_widgets(super::controls::button::SCENE_WIDGETS)
		.expect("each widget's def id is its own");
	// `controls::button::Button` is qualified so it resolves to this crate's
	// widget rather than the bevy_ui `Button` that leaks through
	// `beet_core::prelude` when `bevy_default` is co-enabled.
	app.install_types::<(
		// `Error` is qualified for the same reason as `Button`: the name is common
		// enough that a prelude glob may also define one.
		super::controls::error::Error,
		ErrorText,
		Icon,
	)>();
	// `Toast` is target-neutral, so its tag registration and expiry timer
	// belong to the widget set rather than to the one renderer that pops toasts
	// today (the charcell clipboard). `install_types` is idempotent, so a
	// charcell runtime installing it directly still gets exactly one.
	app.install_types::<ToastPlugin>();
	// the consent control, drawn wherever a package's ask lands, and what the
	// runtime itself asks
	#[cfg(feature = "scene")]
	app.install_types::<(
		super::permission_prompt::PermissionPromptPlugin,
		super::RequestPromptPlugin<beet_scene::prelude::MoveRequest>,
		super::RequestPromptPlugin<beet_scene::prelude::DeviceOffer>,
		super::RequestPromptPlugin<beet_scene::prelude::LateRecords>,
	)>();
	// where the runtime keeps what its user saves, told as they do
	#[cfg(feature = "scene")]
	app.add_observer(super::SavePlaceTold::tell);
	// what the user set of a component, bound by `$user:` and reached by a script
	#[cfg(feature = "scene")]
	app.add_observer(super::UserPlace::answer).add_systems(
		RecordSync,
		super::UserPlace::sync
			.run_if(any_with_component::<UserFieldRef>)
			.in_set(RecordSyncSet::Seed),
	);
	// what a page carries for a thin runtime, described by its def id
	#[cfg(feature = "thin")]
	app.register_type::<crate::prelude::PageTable>();
	#[cfg(feature = "chrome")]
	app.install(CargoFeature::<ChromePlugin>::new("chrome"));
	#[cfg(feature = "panes")]
	app.install(CargoFeature::<super::panes::PanesPlugin>::new("panes"));
	#[cfg(feature = "controls")]
	app.install(CargoFeature::<ControlsPlugin>::new("controls"));
	#[cfg(feature = "editors")]
	app.install(CargoFeature::<EditorsPlugin>::new("editors"));
	#[cfg(feature = "groups")]
	app.install(CargoFeature::<GroupsPlugin>::new("groups"));
	#[cfg(all(
		feature = "net",
		feature = "syntax_highlighting",
		not(target_arch = "wasm32")
	))]
	app.install_types::<super::code_snippet::CodeSnippet>();
	#[cfg(all(feature = "net", feature = "mermaid"))]
	app.install_types::<super::mermaid::Mermaid>();
	#[cfg(all(feature = "net", feature = "scene"))]
	app.install_types::<super::inline_svg::InlineSvg>();
	#[cfg(feature = "scripting")]
	app.install_types::<(
		super::script_picture::ScriptPicture,
		super::script_record::ScriptRecord,
	)>();
}

/// Registers what frames a page, and keeps its stylesheet current: the `chrome`
/// widgets.
#[derive(Default)]
pub struct ChromePlugin;

impl Plugin for ChromePlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(
			Footer,
			Head,
			Header,
			HtmlDocument,
			PageLayout,
			PageBreak,
			ContentLayout,
			Preflight,
			Reset,
			RenderConsole,
		)>()
		.install_types::<(
			Sidebar,
			SidebarScript,
			MenuButton,
			Table,
			RepositoryLink,
			ColorSchemeToggle,
			Stylesheet,
		)>();
		// the scheme toggle is built from its type, so the type says what a page
		// holding one needs
		app.register_type_data::<ColorSchemeToggle, ReflectNeedsRuntime>();
		// a baked `<Stylesheet/>` follows rules registered after it baked; gated on
		// a sheet existing, as a sheet only bakes where the style resources are
		// (a world without them, ie a bare markdown parse, has no `StyleQuery`).
		// The bake cache lives beside the system that invalidates it.
		app.init_resource::<super::StylesheetBakes>().add_systems(
			beet_core::prelude::PostParseTree,
			super::refresh_stylesheets
				.run_if(any_with_component::<super::BakedStylesheet>)
				.after(crate::style::ResolveStylesSet),
		);
		// a tab never runs `PostParseTree`: its sheets re-bake beside the DOM
		// pass, which carries them into the served head
		#[cfg(target_arch = "wasm32")]
		app.add_systems(
			PostUpdate,
			(super::refresh_stylesheets, super::paint_stylesheets)
				.chain()
				.run_if(any_with_component::<super::BakedStylesheet>)
				.before(crate::prelude::DomRenderSet),
		);
		// the theme each terminal session's user set, worn as it arrives
		#[cfg(feature = "scene")]
		app.add_systems(
			RecordSync,
			crate::style::material::UserTheme::follow
				.run_if(any_with_component::<crate::style::material::UserTheme>)
				.in_set(RecordSyncSet::Seed),
		);
		// register the `RenderConsole` rules into the global entity's rule set at build time, so
		// `<Stylesheet>` emits them without coupling a generic widget to the material
		// `classes` module (the line classes are set by `render_console.js`).
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(super::debug::render_console::console_rules());
	}
}

/// Registers the fields and generated forms, and keeps each following its
/// record: the `controls` widgets.
#[derive(Default)]
pub struct ControlsPlugin;

impl Plugin for ControlsPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(
			TextField,
			TextArea,
			NumberField,
			Checkbox,
			Select,
			Form,
			DynamicForm,
			DynamicView,
			Slider,
			SliderField,
			ColorField,
			RecordChanges,
			RecordName,
			NarrowList,
			UserAccountControl,
		)>()
		.register_type::<super::record_action::RecordAction>();
		// a form's controls follow their fields wherever a form renders, a
		// server's or a service worker's page as much as a tab's or a
		// terminal's, so the set registering the controls installs what fills
		// them; what input does to a form is the renderers' (`FormPlugin`)
		app.install_types::<FormSyncPlugin>();
		// a params-bound record's changes follow its record wherever it renders, so a
		// server's first paint shows the url's
		app.install_types::<RecordChangesPlugin>();
		// a view follows the record it reads
		app.register_type_data::<DynamicView, ReflectNeedsRuntime>();
		// the account control shows who its user is as its page opens
		app.register_type_data::<UserAccountControl, ReflectNeedsRuntime>()
			.add_systems(
				Update,
				super::UserAccountView::show
					.run_if(any_with_component::<super::UserAccountView>),
			);
		// where a user's records are, and their move elsewhere
		#[cfg(feature = "scene")]
		app.install_types::<super::UserRecordsControl>()
			.register_type_data::<super::UserRecordsControl, ReflectNeedsRuntime>(
			)
			.add_systems(
				Update,
				super::UserRecordsView::show
					.run_if(any_with_component::<super::UserRecordsView>),
			);
		// a schema-driven widget regenerates its subtree when the schema it renders
		// changes, so a committed schema edit reaches every form and view of it,
		// and a widget reading its document's schema generates itself when the
		// document arrives or its ref retargets. Then the value-driven twin, for
		// the controls a schema alone does not decide: a list's rows, a map's
		// entries, an enum's payload. Both reconcile inside the sync pass, between
		// the read path and the write-back (see `RecordSyncSet::Rebuild`), so a
		// settle, and the render it precedes, sees the generation a record just
		// bound produces.
		app.add_systems(
			RecordSync,
			(
				super::schema_ui::schema_rebuild::rebuild_schema_widgets.run_if(
					super::schema_ui::schema_rebuild::schema_widgets_may_rebuild,
				),
				super::schema_ui::value_rebuild::rebuild_value_widgets,
			)
				.chain()
				.in_set(RecordSyncSet::Rebuild),
		);
		// a list of records' row labels and its delete's undo
		#[cfg(feature = "scene")]
		app.install_types::<super::record_list::RecordListPlugin>();
	}
}

/// Registers a page's user being in a group, and moderating it: the `groups`
/// widgets.
#[cfg(feature = "scene")]
#[derive(Default)]
pub struct GroupsPlugin;

#[cfg(feature = "scene")]
impl Plugin for GroupsPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(
			super::group_controls::GroupControlsPlugin,
			super::moderation_controls::ModerationControlsPlugin,
		)>();
	}
}

/// Registers what edits a document from inside it: the `editors` widgets.
#[cfg(feature = "scene")]
#[derive(Default)]
pub struct EditorsPlugin;

#[cfg(feature = "scene")]
impl Plugin for EditorsPlugin {
	fn build(&self, app: &mut App) {
		// the scene editor: its tag survives a fork as a reflected component, its
		// frame binds the scene it sits in, and its tree and inspector follow the
		// scene's selection
		super::scene_editor::scene_editor_plugin(app);
		// a listed row applied to the component its collection stores, and the
		// component kept as a row, ie named palettes
		app.install_types::<super::component_record::ComponentRecordPlugin>();
		// the designer, a tool built from a document, and its rules: it lists,
		// opens and saves designs in the runtime
		app.install_types::<super::designer::Designer>()
			.register_type_data::<super::designer::Designer, ReflectNeedsRuntime>();
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(super::designer::style::designer_rules());
	}
}

#[cfg(all(test, feature = "widgets"))]
mod test {
	use beet_core::prelude::*;

	/// A runtime derived from its documents holds a family of widgets by what
	/// they name, so a page with a field carries no moderation.
	#[beet_core::test]
	fn a_widget_names_its_family() {
		let mut app = App::new();
		app.add_plugins(super::widget_plugin);
		let registry = app.world().resource::<AppTypeRegistry>().read();
		let feature = |name: &str| {
			let registration = registry.get_with_short_type_path(name).unwrap();
			ReflectCargoFeature::feature_of(&registry, registration.type_id())
		};
		for (widget, family) in [
			("Sidebar", Some("chrome")),
			("TextField", Some("controls")),
			("SceneEditor", Some("editors")),
			("GroupMembership", Some("groups")),
			("ReportControl", Some("groups")),
			("ModerationQueue", Some("groups")),
			("IconButton", None),
		] {
			feature(widget).xpect_eq(family);
		}
	}
}
