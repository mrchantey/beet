//! The web's half of the input tokens: the keys an element's
//! [`Activate`] claim means, projected as its `aria-keyshortcuts`, so a page
//! says what its keys do and the browser's listener has one place to read it.
#[cfg(feature = "style")]
use crate::prelude::*;
use beet_core::prelude::*;

/// A keyboard's own bindings and the keys its claims read as in a browser.
pub struct KeyShortcuts;

impl KeyShortcuts {
	/// The attribute an element's shortcuts are written as, each its
	/// modifiers then its key joined by `+`, separated by spaces, ie
	/// `aria-keyshortcuts="Shift+Enter"`.
	pub const ATTRIBUTE: &'static str = "aria-keyshortcuts";

	/// The elements whose keys are the browser's, as a selector: Enter or
	/// Space on one clicks, toggles, opens or types natively, so no shortcut is
	/// answered there.
	pub const OWNS_KEYS: &'static str =
		"a,button,details,input,option,select,summary,textarea";

	/// The control of the key typing the letter `text`, ie `KeyZ` for `z` or
	/// `Z`, `None` for any other text. A binding names a letter by what it
	/// types, so `Control+KeyZ` is the key marked Z on every layout.
	pub fn letter_control(text: &str) -> Option<SmolStr> {
		let mut chars = text.chars();
		match (chars.next(), chars.next()) {
			(Some(letter), None) if letter.is_ascii_alphabetic() => {
				Some(format!("Key{}", letter.to_ascii_uppercase()).into())
			}
			_ => None,
		}
	}
}

#[cfg(feature = "style")]
impl KeyShortcuts {
	/// What a keyboard binds the aliases of a document's actions to:
	/// [`PrimaryInput`] to `Enter` and [`SecondaryInput`] to `Shift+Enter`.
	pub fn bindings() -> Rule {
		Rule::new()
			.with_value(PrimaryInput, ControlBinding::new("Enter"))
			.with_value(
				SecondaryInput,
				ControlBinding::new("Enter").with_held(vec!["Shift".into()]),
			)
	}

	/// The shortcuts of each element whose [`Activate`] claim a document or
	/// its user declares, an alias nothing in the world binds read from the
	/// keyboard's own [`bindings`](Self::bindings), since a browser is a
	/// surface with a keyboard. A board's own rule, ie the focused element's
	/// activation, is no shortcut, and a control that is no key is skipped.
	pub fn of_world(world: &mut World) -> HashMap<Entity, String> {
		let activate: Token = Activate.into();
		let declares = |rule: &Rule| {
			*rule.origin() != RuleOrigin::UserAgent
				&& rule.declarations().contains_key(activate.key())
		};
		// most pages claim nothing: only a rule's claim, which may match any
		// element, asks the cascade of every one
		let by_rule = world
			.query::<&RuleSet>()
			.iter(world)
			.any(|set| set.rules().any(declares));
		let elements = world
			.query_filtered::<(Entity, Option<&InlineTokens>), With<Element>>()
			.iter(world)
			.filter(|(_, inline)| {
				by_rule
					|| inline.is_some_and(|inline| {
						inline
							.rule()
							.declarations()
							.contains_key(activate.key())
					})
			})
			.map(|(entity, _)| entity)
			.collect::<Vec<_>>();
		if elements.is_empty() {
			return default();
		}
		world.with_state::<RuleSetQuery, _>(|rules| {
			let defaults = Self::bindings();
			let mut memo = CascadeMemo::default();
			elements
				.into_iter()
				.filter_map(|entity| {
					let (rank, value) =
						rules.cascade_ranked(entity, &activate, &mut memo)?;
					if rank.origin == RuleOrigin::UserAgent {
						return None;
					}
					let value = value.clone();
					let binding =
						Binding::declared(&rules, entity, &value, &mut memo)
							.or_else(|| Self::default_of(&defaults, &value))?;
					let shortcuts = binding
						.iter()
						.filter_map(Self::spell)
						.collect::<Vec<_>>();
					(!shortcuts.is_empty())
						.then(|| (entity, shortcuts.join(" ")))
				})
				.collect()
		})
	}

	/// What a keyboard's own `defaults` bind the alias `value` names to.
	fn default_of(defaults: &Rule, value: &TokenValue) -> Option<Binding> {
		let TokenValue::Token(alias) = value else {
			return None;
		};
		match defaults.declarations().get(alias.key())? {
			TokenValue::Value(value) => value.value().clone().into_serde().ok(),
			TokenValue::Token(_) => None,
		}
	}

	/// `binding` as aria spells it, ie `Shift+Enter`, `None` where any of its
	/// controls is no key.
	pub(crate) fn spell(binding: &ControlBinding) -> Option<String> {
		let mut parts = binding
			.held()
			.iter()
			.map(|held| match held.as_str() {
				"Super" => "Meta".xsome(),
				name @ ("Shift" | "Control" | "Alt") => name.xsome(),
				_ => None,
			})
			.map(|part| part.map(str::to_string))
			.collect::<Option<Vec<_>>>()?;
		parts.push(Self::key(binding.control().as_str())?.to_string());
		parts.join("+").xsome()
	}

	/// The `KeyboardEvent.key` of the key control `name`, a letter upper
	/// case as aria writes it.
	fn key(name: &str) -> Option<&str> {
		if let Some(key) = name
			.strip_prefix("Key")
			.or_else(|| name.strip_prefix("Digit"))
			.filter(|key| key.len() == 1)
		{
			return Some(key);
		}
		let function = name
			.strip_prefix('F')
			.is_some_and(|number| number.parse::<u8>().is_ok());
		(function
			|| matches!(
				name,
				"Enter"
					| "Tab" | "Space"
					| "Escape" | "Backspace"
					| "Delete" | "Home"
					| "End" | "PageUp"
					| "PageDown" | "ArrowUp"
					| "ArrowDown" | "ArrowLeft"
					| "ArrowRight"
			))
		.then_some(name)
	}

	/// Whether `shortcuts`, an [`ATTRIBUTE`](Self::ATTRIBUTE)'s value, names
	/// `key`, a `KeyboardEvent.key`, pressed with `held` and no other
	/// modifier, in any case and order. `pre_boot_keys.js` answers the same.
	pub fn names(shortcuts: &str, key: &str, held: &[&str]) -> bool {
		let keys_of = |keys: &mut dyn Iterator<Item = &str>| {
			let mut keys = keys.map(str::to_lowercase).collect::<Vec<_>>();
			keys.sort();
			keys
		};
		let key = if key == " " { "Space" } else { key };
		let pressed = keys_of(&mut held.iter().copied().chain([key]));
		shortcuts
			.split_whitespace()
			.any(|shortcut| keys_of(&mut shortcut.split('+')) == pressed)
	}
}

#[cfg(all(test, feature = "style"))]
mod test {
	use super::*;
	use beet_net::prelude::*;

	#[beet_core::test]
	fn spells_keys_and_skips_a_boards_buttons() {
		let spell = |text: &str| {
			KeyShortcuts::spell(&ControlBinding::parse(text).unwrap())
		};
		spell("Shift+Enter").xpect_eq(Some("Shift+Enter".into()));
		spell("Control+KeyZ").xpect_eq(Some("Control+Z".into()));
		spell("Super+Digit1").xpect_eq(Some("Meta+1".into()));
		spell("ButtonA").xpect_none();
		spell("ButtonA+Enter").xpect_none();
	}

	#[beet_core::test]
	fn names_the_exact_modifiers() {
		KeyShortcuts::names("Enter", "Enter", &[]).xpect_true();
		KeyShortcuts::names("Enter", "Enter", &["Shift"]).xpect_false();
		KeyShortcuts::names("Control+Z Shift+Enter", "Enter", &["Shift"])
			.xpect_true();
		KeyShortcuts::names("Space", " ", &[]).xpect_true();
	}

	/// A document's claim is written for the keyboard, a plain button and a
	/// claim on a control that is no key are not.
	#[beet_core::test]
	fn html_writes_a_claims_keys() {
		let claim = |token: Token| {
			InlineTokens::default().with(Activate, token).unwrap()
		};
		let mut world = (
			crate::style::material::MaterialStylePlugin::default(),
			StylePlugin,
		)
			.into_world();
		let root = world
			.spawn(rsx! {
				<div>
					<button {claim(PrimaryInput.into())}>"More"</button>
					<button {claim(SecondaryInput.into())}>"Less"</button>
					<button>"Plain"</button>
				</div>
			})
			.id();
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				&mut world,
				root,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
			.xpect_contains(r#" aria-keyshortcuts="Enter">More"#)
			.xpect_contains(r#" aria-keyshortcuts="Shift+Enter">Less"#)
			.xpect_contains("<button>Plain");
	}
}
