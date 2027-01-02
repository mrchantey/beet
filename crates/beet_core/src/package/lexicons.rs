//! Beet's own lexicons: the record family, the scene body, the float and the
//! space types, generated from the types that write them.
use crate::prelude::*;

impl LexiconSet {
	/// What a consent screen calls a package space.
	pub const PACKAGE_SPACE_TITLE: &'static str = "Beet package";
	/// What a consent screen calls the space of a package's backups.
	pub const BACKUP_SPACE_TITLE: &'static str = "Beet backups";
	/// What a consent screen calls a person's home.
	pub const HOME_SPACE_TITLE: &'static str = "Beet home";

	/// Beet's lexicons, published by the account whose `_lexicon.<domain>`
	/// records name it ([`lexicon_records`](Self::lexicon_records)), named
	/// under `domain` reversed: `beet.org` for beet's own `org.beet.*`, or a
	/// rehearsal's `beetmania.beet.org` for the same lexicons as
	/// `org.beet.beetmania.*`.
	///
	/// Each record of a package with every component it names, a
	/// [`DocumentRecord`]'s and a [`BackupRecord`]'s among them,
	/// [`FolderRecord`]'s, [`PatchRecord`]'s, [`UpstreamRecord`]'s,
	/// [`AuthorizationRecord`]'s, [`MovedRecord`]'s, [`ActiveRuntimeRecord`]'s
	/// and [`RuntimeCopyRecord`]'s, the scene body a standard site document's
	/// `content` carries inline
	/// and the [`SceneLink`] its `links` carries, the float every record
	/// writes a float as, the [`LexiconShape`] a lexicon says more by, and
	/// the three space types, a package's `org.beet.space.package`, its
	/// backups' `org.beet.space.backup` and a person's home,
	/// `org.beet.space.home`, which define no schema.
	///
	/// `tables` are the typed tables of crates this one cannot name, each a
	/// collection under [`BEET`](Self::BEET) whose lexicon its fields
	/// generate, filled by whoever publishes the set, ie `beet_infra`'s
	/// `AtprotoLexiconBlock` with `beet_net`'s analytics tables.
	///
	/// # Errors
	/// Errors when a table lies outside beet's authority, or a field has no
	/// lexicon form.
	pub fn beet(
		domain: &str,
		tables: impl IntoIterator<Item = CollectionDecl>,
	) -> Result<Self> {
		let mut set = Self::default();
		for table in tables {
			if !table.name.as_str().starts_with(&format!("{}.", Self::BEET)) {
				bevybail!(
					"the table `{}` lies outside beet's authority `{}`, so \
					 its own crate publishes its lexicon",
					table.name,
					Self::BEET
				);
			}
			table.insert_lexicon(&mut set)?;
		}
		set.insert_record::<BranchRecord>()?;
		set.insert_record::<PackageRecord>()?;
		set.insert_record::<ReleaseRecord>()?;
		set.insert_record::<SceneRecord>()?;
		set.insert_record::<EntityRecord>()?;
		set.insert_record::<BackupRecord>()?;
		set.insert_record::<HomeRecord>()?;
		set.insert_record::<DocumentRecord>()?;
		set.insert_collection(
			&FolderRecord::COLLECTION,
			"any",
			&ValueSchema::of::<FolderRecord>(),
		)?;
		set.insert_collection(
			&PatchRecord::COLLECTION,
			"any",
			&PatchRecord::value_schema(),
		)?;
		set.insert_collection(
			&UpstreamRecord::COLLECTION,
			"literal:self",
			&UpstreamRecord::value_schema(),
		)?;
		set.insert_collection(
			&AuthorizationRecord::COLLECTION,
			"any",
			&AuthorizationRecord::value_schema(),
		)?;
		set.insert_collection(
			&MovedRecord::COLLECTION,
			"any",
			&MovedRecord::value_schema(),
		)?;
		set.insert_collection(
			&ActiveRuntimeRecord::COLLECTION,
			"literal:self",
			&ActiveRuntimeRecord::value_schema(),
		)?;
		set.insert_collection(
			&RuntimeCopyRecord::COLLECTION,
			"any",
			&RuntimeCopyRecord::value_schema(),
		)?;
		set.insert(&SceneBody::DEF, Self::scene_body())?;
		set.insert_type::<SceneLink>()?;
		set.insert(&AtprotoValue::FLOAT, Self::float())?;
		set.insert(&LexiconShape::DEF, LexiconShape::schema())?;
		set.insert(
			&SpaceRef::PACKAGE.main(),
			LexiconKind::Space {
				key: "any".into(),
				title: Some(Self::PACKAGE_SPACE_TITLE.into()),
				collections: vec![
					BranchRecord::COLLECTION,
					PackageRecord::COLLECTION,
					ReleaseRecord::COLLECTION,
					SceneRecord::COLLECTION,
					FolderRecord::COLLECTION,
					EntityRecord::COLLECTION,
					DocumentRecord::COLLECTION,
					BackupRecord::COLLECTION,
					PatchRecord::COLLECTION,
					UpstreamRecord::COLLECTION,
					AuthorizationRecord::COLLECTION,
					MovedRecord::COLLECTION,
					ActiveRuntimeRecord::COLLECTION,
					RuntimeCopyRecord::COLLECTION,
				],
			}
			.into(),
		)?;
		set.insert(
			&SpaceRef::BACKUP.main(),
			LexiconKind::Space {
				key: "any".into(),
				title: Some(Self::BACKUP_SPACE_TITLE.into()),
				collections: vec![
					BackupRecord::COLLECTION,
					FolderRecord::COLLECTION,
				],
			}
			.into(),
		)?;
		// a home also holds a record of any component type its owner sets
		// everywhere, ie a theme, whose crates this one cannot name
		set.insert(
			&SpaceRef::HOME.main(),
			LexiconKind::Space {
				key: "literal:self".into(),
				title: Some(Self::HOME_SPACE_TITLE.into()),
				collections: vec![AuthorizationRecord::COLLECTION],
			}
			.into(),
		)?;
		let set = set.summarized();
		let authority = Nsid::authority_of(domain);
		match authority.as_str() {
			Self::BEET => set.xok(),
			authority => set.under_authority(Self::BEET, authority),
		}
	}

	/// The authority beet's own lexicons are named under.
	pub const BEET: &'static str = "org.beet";

	/// `org.beet.scene#body`, a scene body inline in a record: its
	/// components keyed by def id, each value beet's to read.
	fn scene_body() -> LexiconSchema {
		LexiconSchema::from(LexiconKind::Object(LexiconObject {
			properties: [
				(
					SmolStr::new_static("resources"),
					LexiconSchema::unknown(
						"The scene's resources, components keyed by def id.",
					),
				),
				(
					SmolStr::new_static("entities"),
					LexiconSchema::unknown(
						"Each entity's components keyed by def id, by \
						 entity key, the root `0`, in key order: shortest \
						 first, then bytewise.",
					),
				),
			]
			.into_iter()
			.collect(),
			..default()
		}))
		.with_description(
			"A beet scene: its resources and entities, each a map of \
			 components keyed by def id.",
		)
	}

	/// [`AtprotoValue::FLOAT`], a float in a data model that has none.
	fn float() -> LexiconSchema {
		LexiconSchema::from(LexiconKind::Object(LexiconObject {
			required: vec!["value".into()],
			properties: [(
				SmolStr::new_static("value"),
				LexiconSchema::string_format(None),
			)]
			.into_iter()
			.collect(),
			..default()
		}))
		.with_description(
			"A float, as the shortest decimal reading back to the same 64 bit \
			 float, `NaN`, `inf`, `-inf` and `-0` included.",
		)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// Every lexicon as json, keys sorted, one after another.
	fn print(set: &LexiconSet) -> String {
		set.docs()
			.map(|doc| {
				let mut value = Value::from_serde(doc).unwrap();
				value.sort_maps();
				value.to_json_pretty()
			})
			.collect::<Vec<_>>()
			.join("\n")
	}

	#[crate::test]
	fn generates_beets_lexicons() {
		print(&LexiconSet::beet("beet.org", []).unwrap()).xpect_snapshot();
	}

	/// A home record as the protocol's json writes it, its components under
	/// `core`, the lexicon its authority names them by.
	fn home(core: &str) -> Value {
		let mut record = Map::default();
		record.insert("$type", "org.beet.home");
		record.insert(
			format!("{core}#provenance"),
			value!({
				"created": "2026-12-05T00:00:00.000Z",
				"sources": [],
				"ttl": null
			}),
		);
		record.insert(format!("{core}#home"), value!({ "package": "todos" }));
		Value::Map(record)
	}

	/// `record` with the value at `path` replaced by `value`, or removed
	/// for `None`.
	fn with(mut record: Value, path: &[&str], value: Option<Value>) -> Value {
		let mut map = &mut record;
		for key in &path[..path.len() - 1] {
			map = map.get_mut(key).unwrap();
		}
		let map = map.as_map_mut().unwrap();
		let last = path[path.len() - 1];
		match value {
			Some(value) => {
				map.insert(last, value);
			}
			None => {
				map.remove(last);
			}
		}
		record
	}

	/// The validator refuses what a record's lexicon does not allow, naming
	/// where, and keeps a key it does not declare, a plugin's component.
	#[crate::test]
	fn refuses_what_a_lexicon_does_not_say() {
		let set = LexiconSet::beet("beet.org", []).unwrap();
		let core = "org.beet.core";
		let check = |record: Value| {
			set.validate("org.beet.home", &record)
				.map_err(|err| err.to_string())
		};
		check(home(core)).unwrap();
		check(with(
			home(core),
			&["com.example.plugin#route"],
			Some(value!({})),
		))
		.unwrap();
		check(with(home(core), &["org.beet.core#home"], None))
			.unwrap_err()
			.xpect_contains("missing the required `org.beet.core#home`");
		check(with(
			home(core),
			&["org.beet.core#provenance", "created"],
			Some("yesterday".into()),
		))
		.unwrap_err()
		.xpect_contains("org.beet.core#provenance / created")
		.xpect_contains("`datetime`");
		check(with(
			home(core),
			&["org.beet.core#home", "package"],
			Some(3.into()),
		))
		.unwrap_err()
		.xpect_contains("expected a string");
		check(with(
			home(core),
			&["org.beet.core#provenance", "sources"],
			Some(Value::Null),
		))
		.unwrap_err()
		.xpect_contains("not nullable");
	}

	/// A downstream crate's typed table joins the set under beet's
	/// authority, moving with it under a rehearsal's, its own record
	/// beside the rest, and a table outside the authority is refused.
	#[crate::test]
	fn holds_a_crates_typed_tables() {
		let table = |name: &str| {
			CollectionDecl::table(
				Nsid::parse(name).unwrap(),
				RecordKeyKind::Tid,
				ValueSchema::of::<SceneLink>(),
			)
		};
		let set = LexiconSet::beet("beetmania.beet.org", [table(
			"org.beet.net.visit",
		)])
		.unwrap();
		set.get("org.beet.beetmania.net.visit").xpect_some();
		set.lexicon_records()
			.contains(&"_lexicon.net.beetmania.beet.org".to_string())
			.xpect_true();
		LexiconSet::beet("beet.org", [table("com.example.visit")])
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"`com.example.visit` lies outside beet's authority",
			);
	}

	/// A rehearsal's lexicons are beet's under another authority, every id,
	/// reference and record key moved with them, each resolving through its
	/// own `_lexicon` record, the space type through its own.
	#[crate::test]
	fn moves_under_a_rehearsal_authority() {
		let set = LexiconSet::beet("beetmania.beet.org", []).unwrap();
		set.docs()
			.all(|doc| doc.id.as_str().starts_with("org.beet.beetmania."))
			.xpect_true();
		set.lexicon_records().xpect_eq(vec![
			"_lexicon.beetmania.beet.org".to_string(),
			"_lexicon.space.beetmania.beet.org".to_string(),
		]);
		set.validate(
			"org.beet.beetmania.home",
			&with(
				home("org.beet.beetmania.core"),
				&["$type"],
				Some("org.beet.beetmania.home".into()),
			),
		)
		.unwrap();
		LexiconSet::beet("beet.org", [])
			.unwrap()
			.lexicon_records()
			.xpect_eq(vec![
				"_lexicon.beet.org".to_string(),
				"_lexicon.space.beet.org".to_string(),
			]);
	}
}
