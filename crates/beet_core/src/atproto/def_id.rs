//! [`DefId`]: one def of a lexicon, the name a type carries where it is part
//! of a record.
use crate::prelude::*;
use beet_core_shared::prelude::def_name_ext;
use bevy::platform::sync::LazyLock;
use bevy::platform::sync::RwLock;
use bevy::reflect::TypePathTable;
use core::any::TypeId;
use core::borrow::Borrow;

/// One def of a lexicon: an [`Nsid`], `#`, and the def's name, ie
/// `org.beet.ui#theme`. It names a type where it is part of a record, a
/// component's key in a scene body, a lexicon `ref`, a union member's
/// `$type`, a patch's target, where an [`Nsid`] names a lexicon or a
/// collection, a record of its own.
///
/// A lexicon's `main` def is written as atproto writes it, the bare
/// [`Nsid`] (`com.atproto.repo.strongRef`), and parsed either way, so the
/// text is the protocol's; [`explicit`](Self::explicit) spells `#main` out
/// where a reader must tell a def from a collection by its text alone.
///
/// ```
/// # use beet_core::prelude::*;
/// let theme = DefId::parse("org.beet.ui#theme").unwrap();
/// theme.lexicon().as_str().xpect_eq("org.beet.ui");
/// theme.name().xpect_eq("theme");
/// theme.collection().as_str().xpect_eq("org.beet.ui.theme");
///
/// let main = DefId::parse("org.beet.scene#main").unwrap();
/// main.as_str().xpect_eq("org.beet.scene");
/// main.collection().as_str().xpect_eq("org.beet.scene");
/// main.explicit().xpect_eq("org.beet.scene#main");
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect, StringPrimitive,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct DefId(SmolStr);

/// A map keyed by def ids is read by the text of one, unparsed.
impl Borrow<str> for DefId {
	fn borrow(&self) -> &str { &self.0 }
}

impl DefId {
	/// The name of a lexicon's main def, written bare.
	pub const MAIN: &'static str = "main";

	/// Parse a def id, `nsid#name`, or a bare nsid for its `main`.
	///
	/// # Errors
	/// Errors as [`check`](Self::check) refuses.
	pub fn parse(text: &str) -> Result<Self> {
		match Self::check(text) {
			Ok(()) => Self::canonical(text).xok(),
			Err(reason) => bevybail!("def id `{text}` {reason}"),
		}
	}

	/// The rule a def id keeps, the one [`parse`](Self::parse) and
	/// [`def_id!`] check: an [`Nsid`], then an optional `#` and a name of 1
	/// to 63 letters and digits starting with a letter.
	pub const fn check(text: &str) -> Result<(), &'static str> {
		let bytes = text.as_bytes();
		let mut hash = bytes.len();
		let mut index = 0;
		while index < bytes.len() {
			if bytes[index] == b'#' {
				hash = index;
				break;
			}
			index += 1;
		}
		if let Err(reason) = Nsid::check_range(bytes, hash) {
			return Err(reason);
		}
		if hash < bytes.len() && !Nsid::is_name(bytes, hash + 1, bytes.len()) {
			return Err("has an invalid def name: 1 to 63 letters and digits \
				starting with a letter");
		}
		Ok(())
	}

	/// A def id from text [`check`](Self::check) passed, see [`def_id!`].
	#[doc(hidden)]
	pub const fn from_canonical(text: &'static str) -> Self {
		Self(SmolStr::new_static(text))
	}

	/// The def `name` of `lexicon`.
	///
	/// # Errors
	/// Errors when `name` is no def name.
	pub fn new(lexicon: &Nsid, name: &str) -> Result<Self> {
		Self::parse(&format!("{lexicon}#{name}"))
	}

	/// `text`, checked, with a `#main` written bare.
	fn canonical(text: &str) -> Self {
		match text.strip_suffix("#main") {
			Some(bare) => Self(SmolStr::new(bare)),
			None => Self(SmolStr::new(text)),
		}
	}

	/// The lexicon the def belongs to, ie `org.beet.ui` of
	/// `org.beet.ui#theme`.
	pub fn lexicon(&self) -> Nsid { Nsid::from_checked(self.lexicon_str()) }

	/// The def's name, `main` for a bare one.
	pub fn name(&self) -> &str {
		self.0
			.split_once('#')
			.map(|(_, name)| name)
			.unwrap_or(Self::MAIN)
	}

	/// The def's name spelled as a type, ie `ThemeTones` of
	/// `org.beet.ui#themeTones`, how a document writes a type with no path.
	pub fn type_name(&self) -> SmolStr {
		let mut chars = self.name().chars();
		chars
			.next()
			.map(|first| first.to_ascii_uppercase())
			.into_iter()
			.chain(chars)
			.collect()
	}

	/// Whether this is its lexicon's main def.
	pub fn is_main(&self) -> bool { !self.0.contains('#') }

	/// The collection a record of this def is stored in: its lexicon for a
	/// main def, else the lexicon and the def's name joined by `.`, so
	/// `org.beet.ui#theme` is stored in `org.beet.ui.theme`.
	pub fn collection(&self) -> Nsid {
		match self.0.split_once('#') {
			Some((lexicon, name)) => {
				Nsid::from_checked(&format!("{lexicon}.{name}"))
			}
			None => self.lexicon(),
		}
	}

	/// The text with `#main` spelled out, so a reader tells a def from an
	/// nsid by its text alone.
	pub fn explicit(&self) -> String {
		match self.is_main() {
			true => format!("{}#{}", self.0, Self::MAIN),
			false => self.0.to_string(),
		}
	}

	fn lexicon_str(&self) -> &str {
		self.0.split('#').next().unwrap_or_default()
	}
}

/// A def id computed from a type's path, the rule a type that derives no
/// [`LexiconDef`] is named by.
impl DefId {
	/// The def id of `T`: its [`LexiconDef::DEF`]'s rule applied to its
	/// path, its crate's lexicon then its short type path's def name. A
	/// world's [`DefIds`] also honors a crate's declared authority and a
	/// type's override, so read it there wherever a registry is in reach.
	///
	/// A primitive is core's, `u64` as `org.beet.vnd.core#u64`, `()` as
	/// `org.beet.vnd.core#unit`, and a reference names its referent.
	///
	/// Computed once a type, since a walk of a document asks at each entity.
	///
	/// # Panics
	/// Panics when `T`'s path names no crate or no def name, an array or a
	/// tuple, which no stored type is.
	pub fn of<T: TypePath + ?Sized>() -> Self {
		// one map for every `T`: a generic function's static is shared
		static COMPUTED: LazyLock<RwLock<HashMap<TypeId, DefId>>> =
			LazyLock::new(default);
		let type_id = TypeId::of::<T>();
		let computed = COMPUTED
			.read()
			.unwrap_or_else(|err| err.into_inner())
			.get(&type_id)
			.cloned();
		computed.unwrap_or_else(|| {
			let def = Self::of_table(&TypePathTable::of::<T>());
			COMPUTED
				.write()
				.unwrap_or_else(|err| err.into_inner())
				.entry(type_id)
				.or_insert(def)
				.clone()
		})
	}

	/// [`of`](Self::of) the type `table` names, one body for every type.
	///
	/// # Panics
	/// Panics as [`of`](Self::of) does, for a type naming no def id.
	pub fn of_table(table: &TypePathTable) -> Self {
		Self::computed(table, None)
			.ok()
			.flatten()
			.unwrap_or_else(|| panic!("`{}` names no def id", table.path()))
	}

	/// The def id `table` computes to under `authority`. A path naming no
	/// crate is a primitive's or the unit's, both core's, or a reference
	/// naming its referent, `None` for any other, an array or a tuple.
	///
	/// # Errors
	/// Errors when the computed text is no def id, ie a crate's lexicon
	/// past an NSID's limits. A long def name is shortened
	/// ([`def_name_ext::def_name`]).
	pub fn computed(
		table: &TypePathTable,
		authority: Option<&str>,
	) -> Result<Option<Self>> {
		let (crate_name, short_path) = match table.crate_name() {
			Some(crate_name) => (crate_name, table.short_path()),
			None => match Self::pathless_parts(table.path()) {
				Some(parts) => parts,
				None => return None.xok(),
			},
		};
		let text = def_name_ext::def_id(crate_name, authority, short_path);
		Self::parse(&text)
			.map_err(|err| {
				bevyhow!(
					"`{}` names no def id ({err}), so name it with \
					 `#[lexicon_def(def = \"..\")]`",
					table.path()
				)
			})?
			.xsome()
			.xok()
	}

	/// The crate and short path of a path naming no crate: a primitive and
	/// the unit (`unit`) are core's, and a reference names its referent, so
	/// `&str` is `str` and `&alloc::string::String` is `String`, the value
	/// it serializes as. `None` for an array, a tuple or a generic referent.
	fn pathless_parts(path: &str) -> Option<(&str, &str)> {
		let referent = path.trim_start_matches('&').trim_start_matches("mut ");
		match referent {
			"()" => ("core", "unit").xsome(),
			_ if referent.chars().all(|ch| ch.is_ascii_alphanumeric()) => {
				("core", referent).xsome()
			}
			_ if referent.len() < path.len()
				&& referent.chars().all(|ch| {
					ch.is_ascii_alphanumeric() || ch == '_' || ch == ':'
				}) =>
			{
				let (crate_name, _) = referent.split_once("::")?;
				let (_, short_path) = referent.rsplit_once("::")?;
				(crate_name, short_path).xsome()
			}
			_ => None,
		}
	}
}

impl Nsid {
	/// The def `name` of this lexicon, see [`DefId::new`].
	///
	/// # Errors
	/// Errors when `name` is no def name.
	pub fn def(&self, name: &str) -> Result<DefId> { DefId::new(self, name) }

	/// This lexicon's main def, written as the bare nsid.
	pub fn main(&self) -> DefId { DefId(self.as_str().into()) }
}

/// A [`DefId`] known at compile time, its text a literal or a `&'static str`
/// constant checked as it compiles. Write a main def bare.
///
/// ```
/// # use beet_core::prelude::*;
/// const THEME: DefId = def_id!("org.beet.ui#theme");
/// THEME.name().xpect_eq("theme");
/// ```
///
/// ```compile_fail
/// # use beet_core::prelude::*;
/// def_id!("org.beet.ui#");
/// ```
#[macro_export]
macro_rules! def_id {
	($text:expr) => {{
		const _: () = if let ::core::result::Result::Err(reason) =
			$crate::prelude::DefId::check($text)
		{
			::core::panic!("{}", reason)
		};
		const _: () = if $crate::prelude::DefId::ends_main($text) {
			::core::panic!("write a main def as its bare nsid")
		};
		$crate::prelude::DefId::from_canonical($text)
	}};
}

impl DefId {
	/// Whether `text` ends `#main`, which [`def_id!`] refuses so its text is
	/// already canonical.
	#[doc(hidden)]
	pub const fn ends_main(text: &str) -> bool {
		let bytes = text.as_bytes();
		let suffix = b"#main";
		if bytes.len() < suffix.len() {
			return false;
		}
		let start = bytes.len() - suffix.len();
		let mut index = 0;
		while index < suffix.len() {
			if bytes[start + index] != suffix[index] {
				return false;
			}
			index += 1;
		}
		true
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use bevy::reflect::TypePathTable;

	#[crate::test]
	fn parses_either_main() {
		DefId::parse("com.atproto.repo.strongRef")
			.unwrap()
			.xpect_eq(DefId::parse("com.atproto.repo.strongRef#main").unwrap());
	}

	#[crate::test]
	fn rejects_malformed() {
		DefId::parse("org.beet.ui#").unwrap_err();
		DefId::parse("org.beet.ui#the-me").unwrap_err();
		DefId::parse("org.beet#theme").unwrap_err();
		DefId::parse("org.beet.ui#a#b").unwrap_err();
	}

	#[crate::test]
	fn names_a_reference_by_its_referent() {
		DefId::of::<&str>().xpect_eq(DefId::of::<str>());
		DefId::of::<&String>().xpect_eq(DefId::of::<String>());
		DefId::of::<&mut u64>().xpect_eq(DefId::of::<u64>());
	}

	/// A type is named once however often it is asked, the text of its name
	/// the one made first.
	#[crate::test]
	fn computes_a_type_once() {
		let text = |def: DefId| def.as_str().as_ptr();
		let first = DefId::of::<Vec<Provenance>>();
		text(DefId::of::<Vec<Provenance>>()).xpect_eq(text(first.clone()));
		text(DefId::of_table(&TypePathTable::of::<Vec<Provenance>>()))
			.xpect_not_eq(text(first));
	}

	/// A deeply generic type names a def id rather than failing a launch.
	#[crate::test]
	fn names_a_long_generic() {
		type Long = Option<
			Result<
				Vec<Option<Result<Duration, SmolStr>>>,
				Vec<Option<Result<SmolStr, Duration>>>,
			>,
		>;
		DefId::of::<Long>()
			.name()
			.len()
			.xpect_eq(beet_core_shared::def_name_ext::MAX_NAME);
	}

	#[crate::test]
	fn converts_both_ways() {
		let lexicon = nsid!("org.beet.ui");
		let theme = lexicon.def("theme").unwrap();
		theme.as_str().xpect_eq("org.beet.ui#theme");
		theme.lexicon().xpect_eq(lexicon.clone());
		lexicon.main().collection().xpect_eq(lexicon);
	}
}
