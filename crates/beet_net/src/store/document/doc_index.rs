//! [`DocIndexes`]: the indexes a component asks of every folder that may hold
//! it.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::reflect::AppTypeRegistry;
use bevy::reflect::CreateTypeData;
use bevy::reflect::TypeRegistry;

/// A component of a document found by a field of its own, registered as type
/// data with `#[reflect(DocIndexes)]`, so a store never learns what it holds:
/// each [`DocFolder`] keeps the indexes of every type registered.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// #[derive(Default, Reflect, LexiconDef, serde::Serialize, serde::Deserialize)]
/// #[reflect(DocIndexes)]
/// struct Reply {
/// 	subject: SmolStr,
/// }
///
/// impl DocIndexes for Reply {
/// 	fn indexes() -> Vec<TableIndex> {
/// 		vec![TableIndex::over("reply_by_subject", &Self::DEF, ["subject"])]
/// 	}
/// }
/// ```
pub trait DocIndexes {
	/// The indexes over this component ([`TableIndex::over`]), each name
	/// distinct from any other component's.
	fn indexes() -> Vec<TableIndex>;
}

/// By first author, whom a document is credited to: what someone has written
/// is found in any folder.
impl DocIndexes for DocMeta {
	fn indexes() -> Vec<TableIndex> {
		vec![TableIndex::over("document_by_first_author", &Self::DEF, [
			FieldPath::parse("authors.[0]"),
		])]
	}
}

/// [`DocIndexes`] as type data.
#[derive(Debug, Clone)]
pub struct ReflectDocIndexes {
	indexes: fn() -> Vec<TableIndex>,
}

impl<T: DocIndexes> CreateTypeData<T> for ReflectDocIndexes {
	fn create_type_data(_input: ()) -> Self {
		Self {
			indexes: T::indexes,
		}
	}
}

impl ReflectDocIndexes {
	/// The indexes of every type `world` registers, in name order.
	///
	/// ## Errors
	/// Errors as [`registered`](Self::registered) does.
	pub(super) async fn of_world(
		world: &AsyncWorld,
	) -> Result<Vec<TableIndex>> {
		world
			.with(|world: &mut World| {
				Self::registered(&world.resource::<AppTypeRegistry>().read())
			})
			.await
	}

	/// The indexes of every type of `types`, in name order.
	///
	/// ## Errors
	/// Errors where two share a name, and where one reads a field its
	/// component lacks, which its rows would leave null without a word.
	fn registered(types: &TypeRegistry) -> Result<Vec<TableIndex>> {
		let mut indexes = types
			.iter()
			.filter_map(|registration| registration.data::<Self>())
			.flat_map(|declares| (declares.indexes)())
			.collect::<Vec<_>>();
		indexes.sort_by(|a, b| a.name.cmp(&b.name));
		for pair in indexes.windows(2) {
			if pair[0].name == pair[1].name {
				bevybail!(
					"two components each declare a document index `{}`: \
					 give one another name",
					pair[0].name
				);
			}
		}
		for index in &indexes {
			index.check(
				&ValueSchema::Map(MapSchema::Keyed),
				SchemaResolver::default().with_types(types),
			)?;
		}
		indexes.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::store::document::doc_test::Progress;
	use crate::store::document::doc_test::words;

	#[derive(
		Default, Reflect, LexiconDef, serde::Serialize, serde::Deserialize,
	)]
	#[reflect(DocIndexes)]
	struct Misspelled {
		subject: SmolStr,
	}

	impl DocIndexes for Misspelled {
		fn indexes() -> Vec<TableIndex> {
			vec![TableIndex::over("by_misspelled", &Self::DEF, ["sbuject"])]
		}
	}

	/// A folder keeps what each registered component asks for, and one asking
	/// for a field it lacks opens no folder.
	#[beet_core::test]
	async fn a_component_declares_its_index() {
		let mut world = (AsyncPlugin, StorePlugin).into_world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Progress>();
		let root = world
			.spawn((
				PackageStore::root(BlobStore::temp()),
				DocStore::new(TableDocStore::temp()),
			))
			.id();
		let tables = world
			.spawn((
				TableStore::new(InMemoryTableStore::new()),
				BlobStore::temp(),
			))
			.id();
		world.spawn((ChildOf(root), DocFolder {
			path: fwd_path!("jobs"),
			store: Some(tables),
			..default()
		}));
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let store = DocStoreQuery::resolve(&world.entity(root)).await?;
				for (path, subject, author) in [
					("jobs/a", "sow", "actors/ann.md"),
					("jobs/b", "reap", "actors/ben.md"),
				] {
					store
						.create(
							&FwdPath::new(path)?,
							words("job")
								.with(&Progress {
									done: 0.5,
									subject: Some(subject.into()),
								})?
								.with(&DocMeta {
									authors: vec![
										FwdPath::new(author)?.into(),
										fwd_path!("actors/cat.md").into(),
									],
									..default()
								})?,
						)
						.await?;
				}
				store
					.find::<()>(DocFind::new(
						fwd_path!("jobs"),
						"progress_by_subject",
					))
					.await?
					.rows
					.iter()
					.map(|document| document.path().to_string())
					.collect::<Vec<_>>()
					.xpect_eq(vec!["jobs/b", "jobs/a"]);
				// and every document's by its first author
				let by = |author: &'static str| {
					store.find::<()>(
						DocFind::new(
							fwd_path!("jobs"),
							"document_by_first_author",
						)
						.with_scan(IndexScan::default().eq([author])),
					)
				};
				by("actors/ben.md").await?.rows[0]
					.meta()
					.authors
					.xref()
					.xpect_eq(vec![
						fwd_path!("actors/ben.md").into(),
						fwd_path!("actors/cat.md").into(),
					]);
				by("actors/cat.md").await?.rows.len().xpect_eq(0);
				OK
			})
			.await
			.unwrap();

		let types = world.resource::<AppTypeRegistry>();
		types.write().register::<Misspelled>();
		ReflectDocIndexes::registered(&types.read())
			.unwrap_err()
			.to_string()
			.xpect_contains("no field `sbuject`");
	}
}
