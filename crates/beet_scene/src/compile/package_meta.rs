//! The package meta a compile checks of its documents: every field naming
//! another document's schema resolving, every `$prop` read declared and every
//! instance's props completing against its target's [`DocumentSchema`].
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use bevy_reflect::TypeRegistry;

impl SceneSet {
	/// Check every document's interface and every instance of one: each field
	/// naming another document's schema resolves to one declaring fields, no
	/// schema names itself through roots or through fields alone, by path or
	/// by def id,
	/// each `$prop` read is declared, and each instance's props complete against
	/// its target's [`DocumentSchema`], a part a binding fills present.
	///
	/// ## Errors
	/// Errors at the source position of the first refusal.
	pub(super) fn check_props(
		&self,
		types: &TypeRegistry,
		documents: &[alloc::sync::Arc<CompiledDocument>],
	) -> Result {
		let schemas = self.schemas()?;
		let resolver = SchemaResolver::new(&schemas, types);
		for def in self.schema_defs.0.keys() {
			let lookup = resolver.lookup(&SchemaRef::Def(def.clone()));
			if lookup == SchemaLookup::Cyclic {
				bevybail!(
					"the schema `{def}` names itself and nothing else, so no \
					 value is one"
				);
			}
		}
		for document in documents {
			let located = |key: &EntityKey, message: String| {
				bevyhow!("{}: {message}", document.position(key))
			};
			for (key, field, target) in &document.field_documents {
				match resolver
					.lookup(&SchemaRef::Document(target.clone().into()))
				{
					SchemaLookup::Missing => {
						return Err(located(
							key,
							format!(
								"the field `{field}` takes the schema of \
								 `{target}`, which declares no field"
							),
						));
					}
					SchemaLookup::Cyclic => {
						return Err(located(
							&EntityKey::ROOT,
							self.root_cycle(&document.path, &schemas),
						));
					}
					_ => {}
				}
			}
			if let Some(props) = document.record.try_get::<DocumentSchema>()? {
				if let Some(fields) =
					Self::field_cycle(resolver, &props.schema, &document.path)
				{
					return Err(located(
						&EntityKey::ROOT,
						format!(
							"the schema of `{}` names itself through fields \
							 alone (`{}`), so no value is finite: make one \
							 nullable or a list",
							document.path,
							fields.join("`, `")
						),
					));
				}
			}
			let own = document.record.try_get::<DocumentSchema>()?;
			for (key, read) in &document.reads {
				if let Some(message) = Self::undeclared(
					resolver,
					own.as_ref(),
					read,
					&document.path,
				) {
					return Err(located(key, message));
				}
			}
			for instance in &document.instances {
				self.check_instance(resolver, instance)?
					.map_err(|message| located(&instance.key, message))?;
			}
		}
		Ok(())
	}
}

#[cfg(test)]
mod test {
	use super::super::package_compiler::test::*;
	use beet_core::prelude::*;

	/// The [`DocumentSchema`] of `Doc.bsx`, declaring `fields`, compiled
	/// beside an empty entry.
	async fn schema_of(fields: &str) -> DocumentSchema {
		schema_in(&[("todos/Doc.bsx", fields)], "Doc.bsx").await
	}

	/// The [`DocumentSchema`] of the document at `path` among `files`.
	async fn schema_in(files: &[(&str, &str)], path: &str) -> DocumentSchema {
		let mut files = files.to_vec();
		files.push(("todos/main.bsx", "<Entity/>"));
		let source = source(&files).await;
		let report = compile(&source).await.unwrap();
		scene(&source, &report, path)
			.await
			.body()
			.get::<DocumentSchema>()
			.unwrap()
	}

	/// Why `Doc.bsx`, declaring `fields`, failed to compile.
	async fn refused(fields: &str) -> String {
		compile_failed(
			&[("todos/main.bsx", "<Entity/>"), ("todos/Doc.bsx", fields)],
			"Doc.bsx",
		)
		.await
	}

	/// The compile's refusal of `main.bsx` using `widgets/Card.bsx`.
	async fn refused_use(main: &str) -> String {
		compile_err(&[
			("todos/main.bsx", main),
			("todos/widgets/Card.bsx", CARD),
		])
		.await
	}

	const CARD: &str = r#"<StringField name="title" required/>
<U32Field name="count" default=3/>
<section><h2>{$prop:title}</h2></section>"#;

	/// The one named field of a struct root.
	fn field(schema: &DocumentSchema) -> &NamedFieldSchema {
		let ValueSchema::Struct(root) = &schema.schema else {
			panic!("expected a struct root, got {:?}", schema.schema);
		};
		&root.fields[0]
	}

	// rows 1 to 10, what a declaration lowers to

	/// A field with no default takes its zero, and `required` is the instance's
	/// alone.
	#[beet_core::test]
	async fn every_field_has_a_value() {
		let schema = schema_of(r#"<StringField name="title"/>"#).await;
		field(&schema).required.xpect_false();
		field(&schema)
			.on_missing
			.clone()
			.xpect_eq(Some(OnMissing::Zero));
		field(&schema)
			.schema
			.clone()
			.xpect_eq(ValueSchema::String(default()));
		let schema = schema_of(r#"<StringField name="title" required/>"#).await;
		field(&schema).required.xpect_true();
	}

	#[beet_core::test]
	async fn a_width_bounds_its_kind() {
		let schema = schema_of(r#"<U32Field name="count" default=3/>"#).await;
		field(&schema).schema.clone().xpect_eq(ValueSchema::U64(
			U64Schema::bounded(None, Some(u32::MAX as u64), None),
		));
		field(&schema)
			.on_missing
			.clone()
			.xpect_eq(Some(OnMissing::Default(Value::Uint(3))));
	}

	#[beet_core::test]
	async fn nullable_wraps_its_kind() {
		let schema =
			schema_of(r#"<StringField name="label" nullable default="hi"/>"#)
				.await;
		field(&schema)
			.schema
			.clone()
			.xpect_eq(ValueSchema::Optional(Box::new(ValueSchema::String(
				default(),
			))));
		field(&schema)
			.on_missing
			.clone()
			.xpect_eq(Some(OnMissing::Default(Value::str("hi"))));
	}

	#[beet_core::test]
	async fn variants_are_a_unit_enum() {
		let schema = schema_of(
			r#"<EnumField name="tone" variants=["plain", "loud"] default="loud"/>"#,
		)
		.await;
		let ValueSchema::Enum(enumeration) = &field(&schema).schema else {
			panic!("expected an enum");
		};
		enumeration
			.variants
			.iter()
			.map(|variant| (variant.name.as_str(), variant.payload.is_none()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![("plain", true), ("loud", true)]);
		field(&schema)
			.on_missing
			.clone()
			.xpect_eq(Some(OnMissing::Default(Value::str("loud"))));
	}

	/// A group, a list, a map and an enum of units and a payload, nested
	/// fields in declaration order.
	#[beet_core::test]
	async fn composites_snapshot_in_declaration_order() {
		schema_of(
			r#"<GroupField name="stem" label="Stem">
	<F64Field name="zeta" min=0 max=1 step=0.01 default=0.55/>
	<BoolField name="alpha" default=true/>
</GroupField>
<ListField name="tags">
	<StringField/>
</ListField>
<MapField name="scores">
	<I64Field/>
</MapField>
<EnumField name="shape" variants=["none"] default="circle">
	<EnumVariant name="circle"><F64Field name="radius" default=1/></EnumVariant>
</EnumField>"#,
		)
		.await
		.xmap(|schema| json_ext::to_string_pretty(&schema).unwrap())
		.xpect_snapshot();
	}

	#[beet_core::test]
	async fn a_document_field_is_an_eager_import() {
		let files = [
			(
				"todos/logo/Part.bsx",
				r#"<StringField name="palette"/><U8Field name="tone" default=0/>"#,
			),
			(
				"todos/logo/Logo.bsx",
				r#"<DocumentField name="left" document="./Part.bsx" default={palette:"primary", tone:43}/>"#,
			),
		];
		let schema = schema_in(&files, "logo/Logo.bsx").await;
		field(&schema)
			.schema
			.clone()
			.xpect_eq(ValueSchema::document(fwd_path!("logo/Part.bsx")));
	}

	#[beet_core::test]
	async fn a_hex_default_stores_its_color() {
		let schema = schema_of(
			r##"<SchemaField name="accent" schema="org.beet.core#color" default="#ff8800"/>"##,
		)
		.await;
		let Some(OnMissing::Default(default)) = &field(&schema).on_missing
		else {
			panic!("expected a default");
		};
		default
			.clone()
			.into_serde::<bevy::color::Color>()
			.unwrap()
			.xpect_eq(bevy::color::Color::Srgba(
				bevy::color::Srgba::hex("#ff8800").unwrap(),
			));
	}

	#[beet_core::test]
	async fn a_recursive_data_schema_is_valid() {
		schema_in(
			&[(
				"todos/Comment.bsx",
				r#"<StringField name="text"/>
<ListField name="replies"><DocumentField document="./Comment.bsx"/></ListField>"#,
			)],
			"Comment.bsx",
		)
		.await;
	}

	/// A schema-only document compiles to its schema and a body of its fields
	/// alone.
	#[beet_core::test]
	async fn a_schema_only_document() {
		let schema =
			schema_of(r#"<StringField name="label"/><BoolField name="done"/>"#)
				.await;
		let ValueSchema::Struct(root) = schema.schema else {
			panic!("expected a struct root");
		};
		root.fields
			.iter()
			.map(|field| field.key.as_str())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["label", "done"]);
	}

	#[beet_core::test]
	async fn scalar_and_list_roots() {
		let badge = schema_of(
			r#"<StringField default="new" description="The badge's text"/>
<span class="badge">{$prop}</span>"#,
		)
		.await;
		badge
			.schema
			.clone()
			.xpect_eq(ValueSchema::String(default()));
		badge.default.clone().xpect_eq(Some(Value::str("new")));
		badge
			.description
			.clone()
			.xpect_eq(Some("The badge's text".into()));
		let tags = schema_of(
			r#"<ListField><StringField/></ListField>
<ul bx:for="$prop"><li>{$prop}</li></ul>"#,
		)
		.await;
		tags.schema.clone().xpect_eq(ValueSchema::List(ListSchema {
			item: Box::new(ValueSchema::String(default())),
			..default()
		}));
	}

	// rows 11 to 13, uses that pass

	#[beet_core::test]
	async fn uses_that_pass() {
		for main in [
			r#"<Instance document="widgets/Card.bsx" props={title:"x"}/>"#,
			r#"<Instance document="widgets/Card.bsx" props={title:$record:name}/>"#,
		] {
			compile(
				&source(&[
					("todos/main.bsx", main),
					("todos/widgets/Card.bsx", CARD),
				])
				.await,
			)
			.await
			.unwrap();
		}
		compile(
			&source(&[
				(
					"todos/main.bsx",
					r#"<Instance document="N.bsx" props=null/><Instance document="D.bsx"/><Instance document="Z.bsx"/>"#,
				),
				("todos/N.bsx", r#"<StringField nullable/>"#),
				("todos/D.bsx", r#"<U8Field name="a" default=1/>"#),
				// a field with no default reads its zero
				("todos/Z.bsx", r#"<StringField name="b"/>"#),
			])
			.await,
		)
		.await
		.unwrap();
	}

	// rows 14 to 38, declarations refused

	#[beet_core::test]
	async fn refuses_a_name_not_snake_case() {
		refused(r#"<F64Field name="stemAt"/>"#)
			.await
			.xpect_contains("Doc.bsx:1:1")
			.xpect_contains(
				"the field name `stemAt` is not snake case, ie `stem_at`",
			);
	}

	#[beet_core::test]
	async fn refuses_a_field_declared_twice() {
		refused("<StringField name=\"title\"/>\n<StringField name=\"title\"/>")
			.await
			.xpect_contains("Doc.bsx:2:1")
			.xpect_contains("the field `title` is declared twice");
	}

	#[beet_core::test]
	async fn refuses_what_a_kind_does_not_hold() {
		refused(
			r#"<StringField name="x"><StringField name="y"/></StringField>"#,
		)
		.await
		.xpect_contains("the `<StringField>` `x` holds no fields");
		refused(r#"<DocumentField name="x"/>"#)
			.await
			.xpect_contains("the field `x` names no `document`");
		refused(
			r#"<GroupField name="x" default={a:1}><U8Field name="a"/></GroupField>"#,
		)
		.await
		.xpect_contains("has no field `default`");
	}

	#[beet_core::test]
	async fn refuses_an_unknown_schema() {
		refused(r#"<SchemaField name="x" schema="org.beet.core#colr"/>"#)
			.await
			.xpect_contains(
				"unknown schema `org.beet.core#colr` for the field `x`, ie `org.beet.core#color`",
			);
	}

	/// A bound or default its width cannot hold is refused as it lowers, at
	/// the attribute, in the words an instance's mismatch reads.
	#[beet_core::test]
	async fn refuses_a_value_outside_its_width() {
		refused(r#"<U32Field name="x" min=-1/>"#)
			.await
			.xpect_contains("Doc.bsx:1:20")
			.xpect_contains("`min`: expected a `u32`, not -1");
		refused(r#"<U8Field name="x" max=300/>"#)
			.await
			.xpect_contains("`max`: expected a `u8`, not 300");
		refused(r#"<I64Field name="x" step=0.5/>"#)
			.await
			.xpect_contains("`step`: expected an `i64`, not 0.5");
		refused(r#"<U32Field name="x" default="three"/>"#)
			.await
			.xpect_contains("`default`");
	}

	#[beet_core::test]
	async fn refuses_bounds_out_of_order() {
		refused(r#"<F64Field name="x" min=5 max=2/>"#)
			.await
			.xpect_contains("the field `x` has `min` 5 above `max` 2");
		refused(r#"<U8Field name="x" step=0/>"#)
			.await
			.xpect_contains("the `step` of `x` must be above zero");
	}

	#[beet_core::test]
	async fn refuses_a_default_off_its_bounds() {
		refused(r#"<U32Field name="x" max=12 default=20/>"#)
			.await
			.xpect_contains("the default of `x`, 20, is above its `max` 12");
		refused(r#"<F64Field name="x" step=0.25 default=0.3/>"#)
			.await
			.xpect_contains("the default of `x`, 0.3, is off its `step` 0.25");
	}

	#[beet_core::test]
	async fn refuses_bad_variants() {
		refused(r#"<EnumField name="x"/>"#)
			.await
			.xpect_contains("the field `x` has no variants");
		refused(r#"<EnumField name="x" variants=["dark", "dark"]/>"#)
			.await
			.xpect_contains("the variant `dark` of `x` is listed twice");
		refused(
			r#"<EnumField name="x" variants=["a"]><EnumVariant name="a"/></EnumField>"#,
		)
		.await
		.xpect_contains("the variant `a` of `x` is listed twice");
		refused(r#"<EnumField name="x" variants=["a"] default="b"/>"#)
			.await
			.xpect_contains(
				"the default of `x`, `b`, is not one of its variants: `a`",
			);
		refused(r#"<EnumField name="x"><U8Field name="a"/></EnumField>"#)
			.await
			.xpect_contains("the `<EnumField>` `x` holds no fields");
		refused(r#"<StringField name="x"/><EnumVariant name="b"/>"#)
			.await
			.xpect_contains(
				"an `<EnumVariant>` is a child of an `<EnumField>`",
			);
	}

	#[beet_core::test]
	async fn refuses_a_collection_without_one_item() {
		refused(r#"<ListField name="x"/>"#).await.xpect_contains(
			"the list `x` declares no item: add one unnamed field child",
		);
		refused(r#"<ListField name="x"><U8Field/><U8Field/></ListField>"#)
			.await
			.xpect_contains("the list `x` declares 2 items, it takes one");
		refused("<ListField name=\"x\">\n\t<U8Field default=1/>\n</ListField>")
			.await
			.xpect_contains("Doc.bsx:2:2")
			.xpect_contains(
				"the item of `x` takes no `default`, set it on `x`",
			);
	}

	#[beet_core::test]
	async fn refuses_a_field_in_markup() {
		refused("<p/>\n<div><U8Field name=\"x\"/></div>")
			.await
			.xpect_contains("Doc.bsx:2:6")
			.xpect_contains(
				"a `<U8Field>` is a child of the root, a field or a variant, not of `<div>`",
			);
		refused("<p/>\n<template><U8Field name=\"x\"/></template>")
			.await
			.xpect_contains("not of `<template>`");
	}

	#[beet_core::test]
	async fn refuses_a_mixed_or_doubled_root() {
		refused(r#"<U8Field name="a"/><U8Field/>"#)
			.await
			.xpect_contains(
				"the document declares a root field and named fields, it takes one or the other",
			);
		refused(r#"<U8Field required/><p/>"#)
			.await
			.xpect_contains(
				"the root field takes no `required`: an instance passes its props or the document reads its default",
			);
	}

	#[beet_core::test]
	async fn refuses_a_missing_document_schema() {
		refused(r#"<DocumentField name="x" document="./Missing.bsx"/>"#)
			.await
			.xpect_contains(
				"the field `x` takes the schema of `./Missing.bsx`, which is not in the package",
			);
		compile_err(&[
			("todos/main.bsx", "<Entity/>"),
			(
				"todos/Doc.bsx",
				r#"<DocumentField name="x" document="./Plain.bsx"/>"#,
			),
			("todos/Plain.bsx", "<p/>"),
		])
		.await
		.xpect_contains(
			"the field `x` takes the schema of `Plain.bsx`, which declares no field",
		);
	}

	#[beet_core::test]
	async fn refuses_a_schema_naming_itself() {
		compile_err(&[
			("todos/main.bsx", "<Entity/>"),
			("todos/A.bsx", r#"<DocumentField document="./B.bsx"/>"#),
			("todos/B.bsx", r#"<DocumentField document="./A.bsx"/>"#),
		])
		.await
		.xpect_contains(
			"the schema of `A.bsx` names itself: `A.bsx`, `B.bsx`, `A.bsx`",
		);
		compile_err(&[
			("todos/main.bsx", "<Entity/>"),
			(
				"todos/Node.bsx",
				r#"<U8Field name="value"/><DocumentField name="next" document="./Node.bsx"/>"#,
			),
		])
		.await
		.xpect_contains(
			"the schema of `Node.bsx` names itself through fields alone (`next`), so no value is finite: make one nullable or a list",
		);
		// a root nullable is still no value of its own
		compile_err(&[
			("todos/main.bsx", "<Entity/>"),
			(
				"todos/Node.bsx",
				r#"<DocumentField document="./Node.bsx" nullable/>"#,
			),
		])
		.await
		.xpect_contains("the schema of `Node.bsx` names itself");
		// by def id as by path
		let node = |fields: &str| {
			let fields = fields.to_string();
			async move {
				compile_err(&[
					(
						"todos/main.bsx",
						r#"<SchemaDef name="org.beet.beetmania.todo#node" document="Node.bsx"/>"#,
					),
					("todos/Node.bsx", fields.as_str()),
				])
				.await
			}
		};
		node(
			r#"<U8Field name="value"/><SchemaField name="next" schema="org.beet.beetmania.todo#node"/>"#,
		)
		.await
		.xpect_contains("names itself through fields alone (`next`)");
	}

	/// A document offered by id may name itself by its path or that id
	/// where a finite value ends it.
	#[beet_core::test]
	async fn takes_an_offered_shape_naming_itself() {
		for reference in [
			r#"<DocumentField document="./Node.bsx"/>"#,
			r#"<SchemaField schema="org.beet.beetmania.todo#node"/>"#,
		] {
			let files = source(&[
				(
					"todos/main.bsx",
					r#"<SchemaDef name="org.beet.beetmania.todo#node" document="Node.bsx"/>"#,
				),
				(
					"todos/Node.bsx",
					&format!(
						r#"<U8Field name="value"/><ListField name="nodes">{reference}</ListField>"#
					),
				),
			])
			.await;
			compile(&files).await.unwrap();
		}
	}

	// rows 39 to 44, uses and reads refused

	#[beet_core::test]
	async fn refuses_a_use_off_its_schema() {
		refused_use(
			r#"<Instance document="widgets/Card.bsx" props={colour:"red"}/>"#,
		)
		.await
		.xpect_contains("main.bsx:1:1")
		.xpect_contains(
			"widgets/Card.bsx takes no field `colour`: it declares `title`, `count`",
		);
		refused_use(r#"<Instance document="widgets/Card.bsx" props={}/>"#)
			.await
			.xpect_contains("widgets/Card.bsx requires `title`, a `string`");
		refused_use(r#"<Instance document="widgets/Card.bsx"/>"#)
			.await
			.xpect_contains("widgets/Card.bsx requires `title`, a `string`");
		refused_use(
			r#"<Instance document="widgets/Card.bsx" props={title:3}/>"#,
		)
		.await
		.xpect_contains(
			"widgets/Card.bsx takes `title` as a `string`, not an integer",
		);
		refused_use(
			r#"<Instance document="widgets/Card.bsx" props={title:null}/>"#,
		)
		.await
		.xpect_contains("widgets/Card.bsx takes no null for `title`");
	}

	#[beet_core::test]
	async fn refuses_props_to_a_document_declaring_none() {
		compile_err(&[
			(
				"todos/main.bsx",
				r#"<Instance document="widgets/Plain.bsx" props={title:"x"}/>"#,
			),
			("todos/widgets/Plain.bsx", "<p/>"),
		])
		.await
		.xpect_contains(
			"widgets/Plain.bsx declares no field, so it takes no props",
		);
	}

	#[beet_core::test]
	async fn refuses_a_read_the_schema_does_not_declare() {
		compile_err(&[
			("todos/main.bsx", "<Entity/>"),
			(
				"todos/widgets/Card.bsx",
				"<StringField name=\"title\"/>\n<h2>{$prop:titel}</h2>",
			),
		])
		.await
		.xpect_contains("widgets/Card.bsx:2:5")
		.xpect_contains(
			"$prop:titel reads a field widgets/Card.bsx does not declare, ie `title`",
		);
	}

	/// The site logo's declaration compiles, its schema snapshotted, so the
	/// designer and the derivation drawing it build from a tested artifact.
	#[beet_core::test]
	async fn the_logo_declaration_compiles() {
		schema_in(
			&[
				(
					"todos/design/LogoPart.bsx",
					include_str!("../../../../site/design/LogoPart.bsx"),
				),
				(
					"todos/design/Logo.bsx",
					include_str!("../../../../site/design/Logo.bsx"),
				),
			],
			"design/Logo.bsx",
		)
		.await
		.xmap(|schema| json_ext::to_string_pretty(&schema).unwrap())
		.xpect_snapshot();
	}
}
