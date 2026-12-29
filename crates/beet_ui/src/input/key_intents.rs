//! [`KeyIntents`]: the keys the elements of a page claim the page's own
//! [`Intent`]s by, written on them, so a browser's listener judges a key within
//! its own dispatch, before the page's runtime arrives as after.
use crate::prelude::*;
use beet_core::prelude::*;

/// The keys an element claims by an intent the browser has no answer to.
///
/// Stepping focus and activating the focused element are the browser's, whose
/// claims are its [`KeyShortcuts`].
pub struct KeyIntents;

impl KeyIntents {
	/// The attribute an element's keys are written as, each its modifiers then
	/// its key's code joined by `+`, separated by spaces, ie
	/// `data-key-intents="Alt+ArrowLeft Alt+KeyW"`.
	pub const ATTRIBUTE: &'static str = "data-key-intents";

	/// Each modifier a key is held with, in the order they are written.
	pub const MODIFIERS: [&'static str; 4] =
		["Control", "Alt", "Shift", "Super"];

	/// Whether `intent` is one the browser answers itself.
	pub(crate) fn is_browsers(intent: &TokenKey) -> bool {
		[
			TokenKey::of::<Activate>(),
			TokenKey::of::<FocusNext>(),
			TokenKey::of::<FocusPrevious>(),
		]
		.contains(intent)
	}

	/// The control `control` and the modifiers held with it, in one order.
	pub(crate) fn spell(
		is_held: impl Fn(&str) -> bool,
		control: &str,
	) -> String {
		Self::MODIFIERS
			.into_iter()
			.filter(|modifier| is_held(modifier))
			.chain([control])
			.collect::<Vec<_>>()
			.join("+")
	}

	/// The keys of each element a declaration matches where the page boots its
	/// full runtime at once, read from the cascade: a page rendered to be served
	/// is on no surface, so nothing of it is claimed yet.
	pub(crate) fn of_world(world: &mut World) -> HashMap<Entity, String> {
		let awaits_runtime = world
			.query::<AnyOf<(&AwaitsRuntime, &ThinPage)>>()
			.iter(world)
			.any(|(awaits, thin)| {
				awaits.is_some()
					|| thin.is_some_and(|thin| {
						thin.need.full == BootPolicy::Immediate
					})
			});
		if !awaits_runtime {
			return default();
		}
		let intents = world
			.get_resource::<Intents>()
			.into_iter()
			.flat_map(Intents::iter)
			.filter(|intent| !Self::is_browsers(intent.key()))
			.cloned()
			.collect::<Vec<_>>();
		if intents.is_empty() {
			return default();
		}
		let elements = world
			.query_filtered::<Entity, With<Element>>()
			.iter(world)
			.collect::<Vec<_>>();
		world.with_state::<RuleSetQuery, _>(|rules| {
			let mut memo = CascadeMemo::default();
			elements
				.into_iter()
				.filter_map(|entity| {
					let keys = intents
						.iter()
						.filter_map(|intent| {
							Self::declared(&rules, entity, intent, &mut memo)
						})
						.flat_map(|binding| {
							binding
								.iter()
								.map(Self::of_binding)
								.collect::<Vec<_>>()
						})
						.collect::<Vec<_>>();
					(!keys.is_empty()).then(|| (entity, keys.join(" ")))
				})
				.collect()
		})
	}

	/// The binding a declaration matching `entity` claims `intent` with.
	fn declared(
		rules: &RuleSetQuery,
		entity: Entity,
		intent: &Token,
		memo: &mut CascadeMemo,
	) -> Option<Binding> {
		let value = match rules.cascade(entity, intent, memo)?.clone() {
			TokenValue::Value(value) => value.value().clone(),
			TokenValue::Token(alias) => {
				rules.resolve_untyped(entity, &alias, memo)?
			}
		};
		value.into_serde().ok()
	}

	/// `binding` as [`ATTRIBUTE`](Self::ATTRIBUTE) spells it.
	fn of_binding(binding: &ControlBinding) -> String {
		Self::spell(
			|modifier| {
				binding.held().iter().any(|held| held.as_str() == modifier)
			},
			binding.control().as_str(),
		)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	crate::intent!(
		/// The intent the page claims.
		Peel, "peel"
	);

	/// A page booting its runtime at once says the keys its elements claim, one
	/// booting none has nobody to hold them for.
	#[beet_core::test]
	fn html_writes_the_keys_a_runtime_will_answer() {
		for (boot, expected) in [
			(BootPolicy::Immediate, " data-key-intents=\"Alt+KeyP\""),
			(BootPolicy::Never, ""),
		] {
			let mut app = App::new();
			app.add_plugins((TemplatePlugin, StylePlugin))
				.install_types::<Peel>();
			let world = app.world_mut();
			world
				.global_mut()
				.get_or_init::<RuleSet>()
				.extend_rules([Rule::class("beet")
					.with_value(Peel, Binding::parse("Alt+KeyP").unwrap())]);
			let root = world
				.spawn_template(rsx! {
					<div>
						{PageLoader::default().into_snippet(boot)}
						<p class="beet">"beet"</p>
						<p>"carrot"</p>
					</div>
				})
				.unwrap()
				.id();
			crate::widgets::test_ext::render_world(world, root)
				.xpect_contains(&format!("<p class=\"beet\"{expected}>beet"))
				.xpect_contains("<p>carrot");
		}
	}
}
