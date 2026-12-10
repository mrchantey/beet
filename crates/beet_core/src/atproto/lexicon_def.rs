//! [`LexiconDef`]: a type's name in a record, and the registry's lookup both ways.
use crate::prelude::*;
use bevy::reflect::CreateTypeData;
use bevy::reflect::TypeRegistration;
use bevy::reflect::TypeRegistry;
use core::any::TypeId;

/// A type that may appear in a record, named by its [`DefId`], computed from
/// its [`TypePath`]: its crate's lexicon (`org.beet.<crate>` for a `beet_*`
/// crate, the authority its manifest declares, else `org.beet.vnd.<crate>`),
/// `#`, and its ident lower camel cased with each generic argument's ident
/// after it, the module path dropped, `org.beet.core#provenance`, a name past
/// 63 characters shortened to its start and a digest
/// (`def_name_ext::def_name`). A lexicon's
/// main def is written bare, its `main` the type: `org.beet.scene`.
///
/// Derived, never written by hand (`#[derive(LexiconDef)]`, see its docs for the
/// naming rules and the override); a stored type deriving none is named by
/// the same rule at run time ([`DefIds`]). `#[reflect(LexiconDef)]` registers
/// [`ReflectLexiconDef`], so a registry
/// answers the type of a def id and the def id of a type. A component is a def
/// used as a record's key, which is what makes a plugin's component
/// self-describing to any tool.
///
/// ```
/// # use beet_core::prelude::*;
/// Provenance::DEF.as_str().xpect_eq("org.beet.core#provenance");
/// ```
pub trait LexiconDef {
	/// The def's id.
	const DEF: DefId;
}

/// [`LexiconDef`] as type data, registered by `#[reflect(LexiconDef)]`: the def id a
/// record keys this type by.
#[derive(Debug, Clone)]
pub struct ReflectLexiconDef {
	def: DefId,
}

impl ReflectLexiconDef {
	/// The def id this type is keyed by.
	pub fn def(&self) -> &DefId { &self.def }

	/// The registration of the type `def` names, `None` when no registered
	/// type has it.
	pub fn registration<'a>(
		registry: &'a TypeRegistry,
		def: &DefId,
	) -> Option<&'a TypeRegistration> {
		registry.iter().find(|registration| {
			registration
				.data::<Self>()
				.is_some_and(|data| &data.def == def)
		})
	}

	/// The def id of the type `type_id`, `None` when it is no registered def.
	pub fn def_of(registry: &TypeRegistry, type_id: TypeId) -> Option<DefId> {
		registry
			.get_type_data::<Self>(type_id)
			.map(|data| data.def.clone())
	}
}

impl<T: LexiconDef> CreateTypeData<T> for ReflectLexiconDef {
	fn create_type_data(_input: ()) -> Self { Self { def: T::DEF } }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use bevy::reflect::TypeRegistry;
	use core::any::TypeId;

	#[derive(LexiconDef, Reflect)]
	#[reflect(LexiconDef)]
	struct LoadSetsLike;

	#[derive(LexiconDef, Reflect)]
	#[lexicon_def(lexicon = "com.example.plugin")]
	#[reflect(LexiconDef)]
	struct Thing;

	#[derive(LexiconDef)]
	#[lexicon_def(def = "com.example.record")]
	struct Record;

	#[crate::test]
	fn names_by_crate_and_type() {
		LoadSetsLike::DEF
			.as_str()
			.xpect_eq("org.beet.core#loadSetsLike");
		Thing::DEF.as_str().xpect_eq("com.example.plugin#thing");
		Record::DEF.as_str().xpect_eq("com.example.record");
	}

	#[crate::test]
	fn looks_up_both_ways() {
		let mut registry = TypeRegistry::default();
		registry.register::<Thing>();
		ReflectLexiconDef::def_of(&registry, TypeId::of::<Thing>())
			.xpect_eq(Some(Thing::DEF));
		ReflectLexiconDef::registration(&registry, &Thing::DEF)
			.unwrap()
			.type_id()
			.xpect_eq(TypeId::of::<Thing>());
		ReflectLexiconDef::registration(&registry, &LoadSetsLike::DEF)
			.xpect_none();
	}
}
