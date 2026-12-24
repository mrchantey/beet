//! Reading an entry's [`EntryUserStore`] off its body.
use crate::body::CfgPrune;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::reflect::AppTypeRegistry;

/// The `UserTableStore` declarations of an entry's body, for the runtime a tab
/// runs it on.
pub(super) struct UserStoreHoist<'a> {
	/// The entry's body, every branch whole.
	pub body: &'a SceneBody,
	/// The entry's browser runtime, `None` where it has none, so no build
	/// answers a condition and none is there to disagree: the store a browser
	/// alone holds is the tab's.
	pub runtime: Option<&'a Runtime>,
}

impl UserStoreHoist<'_> {
	/// The browser store's name in markup: a type of a browser's binary, so a
	/// native compile reads its declaration by name.
	const STORE: &'static str = "IndexedDbStore";

	/// The store the tab keeps its user's records in, `None` where the entry
	/// declares none a thin runtime reads ([`EntryUserStore`]).
	///
	/// ## Errors
	/// Errors when a condition does not parse or a declaration does not read.
	pub fn store(
		&self,
		types: &AppTypeRegistry,
		def_ids: &DefIds,
	) -> Result<Option<EntryUserStore>> {
		let held = SceneMetaHoist::held(self.body);
		let mut declared = Vec::new();
		for (key, entity) in
			self.body.entities.iter().filter(|(key, entity)| {
				entity.key_of::<UserTableStore>().is_some()
					&& !held.contains(*key)
					&& (self.runtime.is_some() || Self::store_of(entity).is_some())
			}) {
			match self.is_built(key)? {
				Some(true) => declared.push((key, entity)),
				Some(false) => {}
				None => return Ok(None),
			}
		}
		let [(key, entity)] = declared.as_slice() else {
			return Ok(None);
		};
		let Some(tables) = SceneMetaHoist::components::<JsonTableStore>(
			&types.read(),
			def_ids,
			self.body,
		)?
		.into_iter()
		.find_map(|(holder, tables)| (&holder == *key).then_some(tables)) else {
			return Ok(None);
		};
		let Some(store) = Self::store_of(entity) else {
			return Ok(None);
		};
		let field = |name: &str| {
			store
				.get(name)
				.and_then(|value| value.as_str().ok())
				.map(SmolStr::from)
		};
		let Some(database) = field("db_name") else {
			return Ok(None);
		};
		let path = field("subfolder")
			.map(FwdPath::new)
			.transpose()?
			.unwrap_or_default()
			.join(&tables.path().clone().unwrap_or_default());
		EntryUserStore { database, path }.xsome().xok()
	}

	/// The browser store `entity` declares.
	fn store_of(entity: &EntityBody) -> Option<&Value> {
		entity.iter().find_map(|(name, value)| {
			(EntityBody::type_label(name) == Self::STORE).then_some(value)
		})
	}

	/// Whether a tab builds the entity at `key`, every condition on it and
	/// above it holding for the runtime, `None` where one cannot be answered
	/// before the tab runs.
	fn is_built(&self, key: &EntityKey) -> Result<Option<bool>> {
		let registrations = self
			.runtime
			.map(Runtime::registrations)
			.unwrap_or_default();
		let parents = SceneMetaHoist::parents(self.body);
		let mut unanswered = false;
		let mut next = Some(key);
		while let Some(key) = next {
			next = parents.get(key);
			let Some(cfg) = self.body.entities.get(key).and_then(CfgPrune::cfg)
			else {
				continue;
			};
			let condition = BuildCondition::parse(&cfg.cfg)?;
			if self.runtime.is_none() && condition.is_of_build() {
				continue;
			}
			if registrations.is_empty() || !condition.is_of_build() {
				unanswered = true;
				continue;
			}
			// one false condition settles it, whatever another would answer
			if !condition.evaluate(&BsxConditions::default(), &ConditionCx {
				world: &World::new(),
				registrations: &registrations,
			})? {
				return Some(false).xok();
			}
		}
		(!unanswered).then_some(true).xok()
	}
}

#[cfg(all(test, feature = "bsx"))]
mod test {
	use super::*;
	use crate::compile::package_compiler::test::compile_registered;

	/// The store hoisted from a `todos` entry declaring `stores` and a browser
	/// runtime built with `web`.
	async fn hoisted(stores: &str) -> Option<EntryUserStore> {
		hoisted_for(
			r#"<Runtime name="web" platform="browser" features=["web_ui"]/>"#,
			stores,
		)
		.await
	}

	/// The store hoisted from a `todos` entry declaring `runtime` and
	/// `stores`.
	async fn hoisted_for(
		runtime: &str,
		stores: &str,
	) -> Option<EntryUserStore> {
		let entry = format!(
			r#"<Package name="todos" version="0.1.0">{runtime}</Package>
{stores}"#
		);
		compile_registered(&[("todos/main.bsx", &entry)])
			.await
			.unwrap()
			.1
			.body()
			.try_get::<EntryUserStore>()
			.unwrap()
	}

	/// The store of `database` at `path`.
	fn store(database: &str, path: &str) -> Option<EntryUserStore> {
		EntryUserStore {
			database: database.into(),
			path: FwdPath::new(path).unwrap(),
		}
		.xsome()
	}

	/// A declaration built for the tab is hoisted, whatever keeps the
	/// compiling machine from building it.
	#[beet_core::test]
	async fn hoists_the_browsers_store() {
		hoisted(r#"<IndexedDbStore bx:cfg="feature:web" db_name="todos" {(JsonTableStore{path:".records"}, UserTableStore)}/>"#)
			.await
			.xpect_eq(store("todos", ".records"));
		hoisted(r#"<IndexedDbStore db_name="todos" subfolder="mine" {(JsonTableStore, UserTableStore)}/>"#)
			.await
			.xpect_eq(store("todos", "mine"));
	}

	/// The store the tab leaves out is no second one, its own condition or
	/// one above it false there.
	#[beet_core::test]
	async fn answers_each_condition_for_the_tab() {
		hoisted(
			r#"<IndexedDbStore bx:cfg="feature:web" db_name="todos" {(JsonTableStore, UserTableStore)}/>
<Entity bx:cfg="!feature:web"><FsStore path="users" {(JsonTableStore, UserTableStore)}/></Entity>"#,
		)
		.await
		.xpect_eq(store("todos", ""));
		hoisted(r#"<Entity bx:cfg="feature:tui"><IndexedDbStore db_name="todos" {(JsonTableStore, UserTableStore)}/></Entity>"#)
			.await
			.xpect_none();
	}

	/// With no browser runtime to answer a condition on the build, the store a
	/// browser alone holds is the tab's, whichever others are declared.
	#[beet_core::test]
	async fn answers_for_a_thin_runtime_alone() {
		let thin = r#"<Runtime name="thin" platform="thin-web"/>"#;
		hoisted_for(
			thin,
			r#"<IndexedDbStore bx:cfg="feature:web" db_name="todos" {(JsonTableStore, UserTableStore)}/>
<FsStore bx:cfg="!feature:web" path="users" {(JsonTableStore, UserTableStore)}/>"#,
		)
		.await
		.xpect_eq(store("todos", ""));
		hoisted_for(
			thin,
			r#"<IndexedDbStore bx:cfg="env:HOME" db_name="todos" {(JsonTableStore, UserTableStore)}/>"#,
		)
		.await
		.xpect_none();
	}

	/// What only the tab can answer, or a full runtime alone reads, is not
	/// hoisted.
	#[beet_core::test]
	async fn leaves_the_rest_to_a_full_runtime() {
		for stores in [
			"",
			r#"<IndexedDbStore bx:cfg="env:HOME" db_name="todos" {(JsonTableStore, UserTableStore)}/>"#,
			r#"<LocalStorageStore store_name="todos" {(JsonTableStore, UserTableStore)}/>"#,
			r#"<IndexedDbStore db_name="todos" {(JsonTableStore)}/>"#,
			r#"<IndexedDbStore db_name="one" {(JsonTableStore, UserTableStore)}/>
<IndexedDbStore db_name="two" {(JsonTableStore, UserTableStore)}/>"#,
		] {
			hoisted(stores).await.xpect_none();
		}
	}
}
