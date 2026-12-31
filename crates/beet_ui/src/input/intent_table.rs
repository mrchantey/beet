//! [`IntentTable`], several [`Intent`]s declared together by
//! [`intent_table!`](crate::intent_table).
use crate::prelude::*;
use beet_core::prelude::*;

/// Several [`Intent`]s declared together by
/// [`intent_table!`](crate::intent_table), each with what it asks for and the
/// keys meaning it. Installing it by type installs each, binding none: where
/// the keys apply is the rule [`bind`](Self::bind) is given.
pub trait IntentTable: TypeInstaller {
	/// What an intent of the table asks for.
	type Asks;

	/// What `edge` asks for, `None` where its intent is not of this table.
	fn asked(edge: &IntentEdge) -> Option<Self::Asks>;

	/// `rule` with every intent bound to its keys.
	fn bind(rule: Rule) -> Rule;

	/// `rule` with every intent bound to nothing, for what gives their keys
	/// another meaning.
	fn unbind(rule: Rule) -> Rule;

	/// Every intent and its doc, in reading order.
	fn described() -> Vec<(Token, &'static str)>;
}

/// Declares an [`IntentTable`]: a row for each [`Intent`] of its doc, its type,
/// its name in markup, what it asks for and the keys meaning it, `,` separating
/// several.
///
/// ```
/// # use beet_ui::prelude::*;
/// # use beet_core::prelude::*;
/// pub enum Leap {
/// 	Up,
/// 	Down,
/// }
/// beet_ui::intent_table!(
/// 	/// How a player leaps.
/// 	pub LeapIntents: Leap {
/// 		/// Leaps up.
/// 		LeapUp, "leap-up", Leap::Up, "KeyW, ArrowUp";
/// 		/// Leaps down.
/// 		LeapDown, "leap-down", Leap::Down, "KeyS, ArrowDown";
/// 	}
/// );
/// App::new().install_types::<LeapIntents>();
/// ```
#[macro_export]
macro_rules! intent_table {
	(
		$(#[$meta:meta])*
		$vis:vis $table:ident: $asks:ty {
			$(
				$(#[doc = $does:literal])+
				$intent:ident, $name:literal, $ask:expr, $keys:literal;
			)*
		}
	) => {
		$($crate::intent!($(#[doc = $does])+ $intent, $name);)*

		$(#[$meta])*
		$vis struct $table;

		impl ::beet_core::prelude::TypeInstaller for $table {
			fn install(app: &mut ::beet_core::prelude::App) {
				$(<$intent as ::beet_core::prelude::TypeInstaller>::install(app);)*
			}
		}

		impl $crate::prelude::IntentTable for $table {
			type Asks = $asks;

			fn asked(
				edge: &$crate::prelude::IntentEdge,
			) -> Option<Self::Asks> {
				$(if edge.is::<$intent>() { return Some($ask); })*
				None
			}

			fn bind(rule: $crate::prelude::Rule) -> $crate::prelude::Rule {
				rule$(.with_value(
					$intent,
					$crate::prelude::Binding::parse($keys)
						.expect("a key's name"),
				))*
			}

			fn unbind(rule: $crate::prelude::Rule) -> $crate::prelude::Rule {
				rule$(.with_value(
					$intent,
					$crate::prelude::Binding::default(),
				))*
			}

			fn described() -> ::beet_core::prelude::Vec<(
				$crate::prelude::Token,
				&'static str,
			)> {
				::beet_core::prelude::vec![
					$(($intent.into(), concat!($($does),+).trim())),*
				]
			}
		}
	};
}
