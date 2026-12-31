//! [`ReflectFrontmatter`]: which components are a document's frontmatter, ie
//! its root entity's metadata rather than its content.
use crate::prelude::*;
use bevy::reflect::CreateTypeData;

/// Type data marking a component as frontmatter, derived by
/// `#[reflect(Frontmatter)]` on a `Component + LexiconDef + Serialize` type:
/// metadata a document's root entity declares, which its package lists with no
/// scene fetched ([`SceneRef::meta`]).
///
/// Frontmatter is those components, and never the text format a document
/// writes them in: a markdown document writes them as the TOML or YAML block
/// it leads with, a BSX document as its root's spreads. A block writes
/// [`DocMeta`] unsectioned and every other as its own `[Component]` table.
///
/// Naming a document there never loads it: each [`DocPath`] such a component
/// holds is an [`ImportKind::Lazy`] edge, so a page crediting its author
/// fetches nothing of the author's, and a path naming no document still fails
/// the compile.
///
/// It reads the fields a written block declares, those the component's
/// default does not hold where it reflects one (`#[reflect(Default)]`), else
/// every field it holds, in field order.
#[derive(Clone)]
pub struct ReflectFrontmatter {
	fields: fn(
		EntityRef,
		Option<&dyn Reflect>,
	) -> Option<Result<Vec<(SmolStr, Value)>>>,
}

impl ReflectFrontmatter {
	/// The fields of the component on `entity` that `default` does not hold,
	/// every field where there is none, in field order, `None` where `entity`
	/// lacks the component. An absent value is left out, since a block has no
	/// spelling for it.
	pub fn fields(
		&self,
		entity: EntityRef,
		default: Option<&dyn Reflect>,
	) -> Option<Result<Vec<(SmolStr, Value)>>> {
		(self.fields)(entity, default)
	}

	/// The [`fields`](Self::fields) of `component`.
	fn fields_of<T: Serialize>(
		component: &T,
		default: Option<&T>,
	) -> Result<Vec<(SmolStr, Value)>> {
		let default = default.map(Value::from_serde).transpose()?;
		Value::from_serde(component)?
			.as_map()?
			.into_iter()
			.filter(|(key, value)| {
				!value.is_null()
					&& default.as_ref().and_then(|default| default.get(key))
						!= Some(*value)
			})
			.map(|(key, value)| (key.clone(), value.clone()))
			.collect::<Vec<_>>()
			.xok()
	}
}

impl<T: Component + Reflect + LexiconDef + Serialize> CreateTypeData<T>
	for ReflectFrontmatter
{
	fn create_type_data(_input: ()) -> Self {
		Self {
			fields: |entity, default| {
				entity.get::<T>().map(|component| {
					Self::fields_of(
						component,
						default.and_then(|default| default.downcast_ref::<T>()),
					)
				})
			},
		}
	}
}
