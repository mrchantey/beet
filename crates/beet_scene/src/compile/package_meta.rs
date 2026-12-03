//! The package meta a compile checks of its documents: every field naming
//! another document's schema resolving, every `@prop` read declared and every
//! use's props completing against its target's [`Props`].
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use bevy_reflect::TypeRegistry;

impl SceneSet {
	/// Check every document's interface and every use of one: each field
	/// naming another document's schema resolves to one declaring fields, no
	/// schema names itself through roots or through required fields alone,
	/// each `@prop` read is declared, and each use's props complete against
	/// its target's [`Props`], a part a binding fills present.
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
			if let Some(props) = document.record.try_get::<Props>()? {
				if let Some(fields) = Self::required_cycle(
					resolver,
					&props.schema,
					&document.path,
				) {
					return Err(located(
						&EntityKey::ROOT,
						format!(
							"the schema of `{}` names itself through required \
							 fields alone (`{}`), so no value is finite: make one \
							 optional, nullable or a list",
							document.path,
							fields.join("`, `")
						),
					));
				}
			}
			let own = document.record.try_get::<Props>()?;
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
			for use_site in &document.uses {
				self.check_use(resolver, use_site)?
					.map_err(|message| located(&use_site.key, message))?;
			}
		}
		Ok(())
	}
}

#[cfg(test)]
mod test {
	use super::super::package_compiler::test::*;
	use beet_core::prelude::*;

	/// The [`Props`] of `Doc.bsx`, declaring `fields`, compiled beside an
	/// empty entry.
	async fn props_of(fields: &str) -> Props {
		props_in(&[("todos/Doc.bsx", fields)], "Doc.bsx").await
	}

	/// The [`Props`] of the document at `path` among `files`.
	async fn props_in(files: &[(&str, &str)], path: &str) -> Props {
		let mut files = files.to_vec();
		files.push(("todos/main.bsx", "<Fragment/>"));
		let source = source(&files).await;
		let report = compile(&source).await.unwrap();
		scene(&source, &report, path)
			.await
			.body()
			.get::<Props>()
			.unwrap()
	}

	/// The compile's refusal of `Doc.bsx`, declaring `fields`.
	async fn refused(fields: &str) -> String {
		compile_err(&[
			("todos/main.bsx", "<Fragment/>"),
			("todos/Doc.bsx", fields),
		])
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

	const CARD: &str = r#"<Field name="title" schema="string"/>
<Field name="count" schema="u32" default={3}/>
<section><h2>{@prop:title}</h2></section>"#;

	/// The one named field of a struct root.
	fn field(props: &Props) -> &NamedFieldSchema {
		let ValueSchema::Struct(schema) = &props.schema else {
			panic!("expected a struct root, got {:?}", props.schema);
		};
		&schema.fields[0]
	}

	// rows 1 to 10, what a declaration lowers to

	#[beet_core::test]
	async fn a_required_string() {
		let props = props_of(r#"<Field name="title" schema="string"/>"#).await;
		field(&props).required.xpect_true();
		field(&props)
			.schema
			.clone()
			.xpect_eq(ValueSchema::String(default()));
	}

	#[beet_core::test]
	async fn a_width_word_bounds_its_kind() {
		let props =
			props_of(r#"<Field name="count" schema="u32" default={3}/>"#).await;
		field(&props)
			.schema
			.clone()
			.xpect_eq(ValueSchema::U64(U64Schema {
				constraints: vec![U64Constraint::Max(U64Max::new(
					u32::MAX as u64,
				))],
			}));
		field(&props)
			.on_missing
			.clone()
			.xpect_eq(Some(OnMissing::Default(Value::Uint(3))));
	}

	#[beet_core::test]
	async fn optional_and_nullable_are_two_facts() {
		let props =
			props_of(r#"<Field name="ratio" schema="f64" optional/>"#).await;
		field(&props).required.xpect_false();
		let props = props_of(
			r#"<Field name="label" schema="string" optional nullable default="hi"/>"#,
		)
		.await;
		field(&props)
			.schema
			.clone()
			.xpect_eq(ValueSchema::Optional(Box::new(ValueSchema::String(
				default(),
			))));
		field(&props)
			.on_missing
			.clone()
			.xpect_eq(Some(OnMissing::Default(Value::str("hi"))));
	}

	#[beet_core::test]
	async fn options_are_a_unit_enum() {
		let props = props_of(
			r#"<Field name="tone" options={["plain", "loud"]} default="plain"/>"#,
		)
		.await;
		let ValueSchema::Enum(schema) = &field(&props).schema else {
			panic!("expected an enum");
		};
		schema
			.variants
			.iter()
			.map(|variant| (variant.name.as_str(), variant.payload.is_none()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![("plain", true), ("loud", true)]);
	}

	/// A group, a list, a map and an enum of variants, nested fields in
	/// declaration order.
	#[beet_core::test]
	async fn composites_snapshot_in_declaration_order() {
		props_of(
			r#"<Field name="stem" label="Stem">
	<Field name="zeta" schema="f64" min={0} max={1} step={0.01} default={0.55}/>
	<Field name="alpha" schema="bool" default={true}/>
</Field>
<Field name="tags" schema="list" optional>
	<Field schema="string"/>
</Field>
<Field name="scores" schema="map">
	<Field schema="i64"/>
</Field>
<Field name="shape" default="none">
	<Variant name="none"/>
	<Variant name="circle"><Field name="radius" schema="f64" default={1}/></Variant>
</Field>"#,
		)
		.await
		.xmap(|props| json_ext::to_string_pretty(&props).unwrap())
		.xpect_snapshot();
	}

	#[beet_core::test]
	async fn a_document_field_is_an_eager_import() {
		let files = [
			(
				"todos/logo/Part.bsx",
				r#"<Field name="palette" schema="string"/><Field name="tone" schema="u8" default={0}/>"#,
			),
			(
				"todos/logo/Logo.bsx",
				r#"<Field name="left" document="./Part.bsx" default={{palette:"primary", tone:43}}/>"#,
			),
		];
		let props = props_in(&files, "logo/Logo.bsx").await;
		field(&props)
			.schema
			.clone()
			.xpect_eq(ValueSchema::document(fwd_path!("logo/Part.bsx")));
	}

	#[beet_core::test]
	async fn a_hex_default_stores_its_color() {
		let props = props_of(
			r##"<Field name="accent" schema="org.beet.core#color" default="#ff8800"/>"##,
		)
		.await;
		let Some(OnMissing::Default(default)) = &field(&props).on_missing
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
		props_in(
			&[(
				"todos/Comment.bsx",
				r#"<Field name="text" schema="string"/>
<Field name="replies" schema="list" optional><Field document="./Comment.bsx"/></Field>"#,
			)],
			"Comment.bsx",
		)
		.await;
	}

	/// A schema-only document compiles to its schema and a body of its fields
	/// alone.
	#[beet_core::test]
	async fn a_schema_only_document() {
		let props = props_of(
			r#"<Field name="label" schema="string"/><Field name="done" schema="bool"/>"#,
		)
		.await;
		let ValueSchema::Struct(schema) = props.schema else {
			panic!("expected a struct root");
		};
		schema
			.fields
			.iter()
			.map(|field| field.key.as_str())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["label", "done"]);
	}

	#[beet_core::test]
	async fn scalar_and_list_roots() {
		let badge = props_of(
			r#"<Field schema="string" default="new" description="The badge's text"/>
<span class="badge">{@prop}</span>"#,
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
		let tags = props_of(
			r#"<Field schema="list"><Field schema="string"/></Field>
<ul bx:for="@prop"><li>{@prop}</li></ul>"#,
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
			r#"<Instance document="widgets/Card.bsx" props={{title:"x"}}/>"#,
			r#"<Instance document="widgets/Card.bsx" props={{title:@doc:name}}/>"#,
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
					r#"<Instance document="N.bsx" props={null}/><Instance document="D.bsx"/>"#,
				),
				("todos/N.bsx", r#"<Field schema="string" nullable/>"#),
				(
					"todos/D.bsx",
					r#"<Field name="a" schema="u8" default={1}/>"#,
				),
			])
			.await,
		)
		.await
		.unwrap();
	}

	// rows 14 to 38, declarations refused

	#[beet_core::test]
	async fn refuses_a_name_not_snake_case() {
		refused(r#"<Field name="stemAt" schema="f64"/>"#)
			.await
			.xpect_contains("Doc.bsx:1:1")
			.xpect_contains(
				"the field name `stemAt` is not snake case, ie `stem_at`",
			);
	}

	#[beet_core::test]
	async fn refuses_a_field_declared_twice() {
		refused("<Field name=\"title\" schema=\"string\"/>\n<Field name=\"title\" schema=\"string\"/>")
			.await
			.xpect_contains("Doc.bsx:2:1")
			.xpect_contains("the field `title` is declared twice");
	}

	#[beet_core::test]
	async fn refuses_a_field_of_no_kind_or_two() {
		refused(r#"<Field name="x"/>"#).await.xpect_contains(
			"the field `x` declares no kind: give it `schema`, `document`, `options` or child fields",
		);
		compile_err(&[
			("todos/main.bsx", "<Fragment/>"),
			(
				"todos/Doc.bsx",
				r#"<Field name="x" schema="string" document="./A.bsx"/>"#,
			),
			("todos/A.bsx", r#"<Field name="a" schema="u8"/>"#),
		])
		.await
		.xpect_contains(
			"the field `x` declares its kind twice, by `schema` and by `document`",
		);
	}

	#[beet_core::test]
	async fn refuses_an_unknown_schema() {
		refused(r#"<Field name="x" schema="strng"/>"#)
			.await
			.xpect_contains(
				"unknown schema `strng` for the field `x`, ie `string`",
			);
	}

	#[beet_core::test]
	async fn refuses_bounds_on_no_number() {
		refused(r#"<Field name="x" schema="string" min={1}/>"#)
			.await
			.xpect_contains(
				"the field `x` is a `string`, and `min` bounds a number",
			);
		refused(r#"<Field name="x" options={["a"]} min={1}/>"#)
			.await
			.xpect_contains(
				"the field `x` is a `enum`, and `min` bounds a number",
			);
	}

	#[beet_core::test]
	async fn refuses_bounds_outside_the_kind() {
		refused(r#"<Field name="x" schema="u32" min={-1}/>"#)
			.await
			.xpect_contains("the `min` of `x`, -1, is outside a `u32`");
		refused(r#"<Field name="x" schema="u8" max={300}/>"#)
			.await
			.xpect_contains("the `max` of `x`, 300, is outside a `u8`");
		refused(r#"<Field name="x" schema="i64" step={0.5}/>"#)
			.await
			.xpect_contains("the `step` of `x` must be an integer");
		refused(r#"<Field name="x" schema="f64" min={5} max={2}/>"#)
			.await
			.xpect_contains("the field `x` has `min` 5 above `max` 2");
	}

	#[beet_core::test]
	async fn refuses_a_default_off_its_schema() {
		refused(r#"<Field name="x" schema="u32" max={12} default={20}/>"#)
			.await
			.xpect_contains("the default of `x`, 20, is above its `max` 12");
		refused(r#"<Field name="x" schema="f64" step={0.25} default={0.3}/>"#)
			.await
			.xpect_contains("the default of `x`, 0.3, is off its `step` 0.25");
		refused(r#"<Field name="x" schema="u32" default="three"/>"#)
			.await
			.xpect_contains("the default of `x` is a string, not a `u32`");
	}

	#[beet_core::test]
	async fn refuses_bad_options() {
		refused(r#"<Field name="x" options={[]}/>"#)
			.await
			.xpect_contains("the field `x` has no options");
		refused(r#"<Field name="x" options={["dark", "dark"]}/>"#)
			.await
			.xpect_contains("the option `dark` of `x` is listed twice");
	}

	#[beet_core::test]
	async fn refuses_a_collection_without_one_item() {
		refused(r#"<Field name="x" schema="list"/>"#)
			.await
			.xpect_contains(
				"the list `x` declares no item: add one unnamed `<Field>` child",
			);
		refused(r#"<Field name="x" schema="list"><Field schema="u8"/><Field schema="u8"/></Field>"#)
			.await
			.xpect_contains("the list `x` declares 2 items, it takes one");
		refused("<Field name=\"x\" schema=\"list\">\n\t<Field schema=\"u8\" default={1}/>\n</Field>")
			.await
			.xpect_contains("Doc.bsx:2:2")
			.xpect_contains("the item of `x` takes no `default`, set it on `x`");
	}

	#[beet_core::test]
	async fn refuses_bad_variants() {
		refused(
			r#"<Field name="x"><Variant name="a"/><Variant name="b"/></Field>"#,
		)
		.await
		.xpect_contains("every variant of `x` is a unit, write `options`");
		refused(r#"<Field name="x"><Field name="a" schema="u8"/><Variant name="b"/></Field>"#)
			.await
			.xpect_contains("the field `x` mixes fields and variants");
		refused(r#"<Field name="x" schema="string"/><Variant name="b"/>"#)
			.await
			.xpect_contains("a `<Variant>` is a child of a `<Field>`");
	}

	#[beet_core::test]
	async fn refuses_a_group_default() {
		refused(
			r#"<Field name="x" default={{a:1}}><Field name="a" schema="u8"/></Field>"#,
		)
		.await
		.xpect_contains(
			"the group `x` takes no `default`, its fields carry theirs",
		);
	}

	#[beet_core::test]
	async fn refuses_a_field_in_markup() {
		refused("<p/>\n<div><Field name=\"x\" schema=\"u8\"/></div>")
			.await
			.xpect_contains("Doc.bsx:2:6")
			.xpect_contains(
				"a `<Field>` is a child of the root, a field or a variant, not of `<div>`",
			);
		refused("<p/>\n<template><Field name=\"x\" schema=\"u8\"/></template>")
			.await
			.xpect_contains("not of `<template>`");
	}

	#[beet_core::test]
	async fn refuses_a_mixed_or_doubled_root() {
		refused(r#"<Field name="a" schema="u8"/><Field schema="u8"/>"#)
			.await
			.xpect_contains(
				"the document declares a root field and named fields, it takes one or the other",
			);
		refused(r#"<Field schema="u8" optional/><p/>"#)
			.await
			.xpect_contains(
				"the root field takes no `optional`: give it a `default` or `nullable`",
			);
	}

	#[beet_core::test]
	async fn refuses_a_missing_document_schema() {
		refused(r#"<Field name="x" document="./Missing.bsx"/>"#)
			.await
			.xpect_contains(
				"the field `x` takes the schema of `./Missing.bsx`, which is not in the package",
			);
		compile_err(&[
			("todos/main.bsx", "<Fragment/>"),
			(
				"todos/Doc.bsx",
				r#"<Field name="x" document="./Plain.bsx"/>"#,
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
			("todos/main.bsx", "<Fragment/>"),
			("todos/A.bsx", r#"<Field document="./B.bsx"/>"#),
			("todos/B.bsx", r#"<Field document="./A.bsx"/>"#),
		])
		.await
		.xpect_contains(
			"the schema of `A.bsx` names itself: `A.bsx`, `B.bsx`, `A.bsx`",
		);
		compile_err(&[
			("todos/main.bsx", "<Fragment/>"),
			(
				"todos/Node.bsx",
				r#"<Field name="value" schema="u8"/><Field name="next" document="./Node.bsx"/>"#,
			),
		])
		.await
		.xpect_contains(
			"the schema of `Node.bsx` names itself through required fields alone (`next`), so no value is finite: make one optional, nullable or a list",
		);
	}

	// rows 39 to 44, uses and reads refused

	#[beet_core::test]
	async fn refuses_a_use_off_its_schema() {
		refused_use(
			r#"<Instance document="widgets/Card.bsx" props={{colour:"red"}}/>"#,
		)
		.await
		.xpect_contains("main.bsx:1:1")
		.xpect_contains(
			"widgets/Card.bsx takes no field `colour`: it declares `title`, `count`",
		);
		refused_use(r#"<Instance document="widgets/Card.bsx" props={{}}/>"#)
			.await
			.xpect_contains("widgets/Card.bsx requires `title`, a `string`");
		refused_use(
			r#"<Instance document="widgets/Card.bsx" props={{title:3}}/>"#,
		)
		.await
		.xpect_contains(
			"widgets/Card.bsx takes `title` as a `string`, not an integer",
		);
		refused_use(
			r#"<Instance document="widgets/Card.bsx" props={{title:null}}/>"#,
		)
		.await
		.xpect_contains("widgets/Card.bsx takes no null for `title`");
	}

	#[beet_core::test]
	async fn refuses_props_to_a_document_declaring_none() {
		compile_err(&[
			(
				"todos/main.bsx",
				r#"<Instance document="widgets/Plain.bsx" props={{title:"x"}}/>"#,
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
			("todos/main.bsx", "<Fragment/>"),
			(
				"todos/widgets/Card.bsx",
				"<Field name=\"title\" schema=\"string\"/>\n<h2>{@prop:titel}</h2>",
			),
		])
		.await
		.xpect_contains("widgets/Card.bsx:2:5")
		.xpect_contains(
			"@prop:titel reads a field widgets/Card.bsx does not declare, ie `title`",
		);
	}

	/// The logo's whole input declaration compiles, its schema snapshotted, so
	/// a designer builds from a tested artifact.
	#[beet_core::test]
	async fn the_logo_declaration_compiles() {
		props_in(
			&[
				("todos/logo/Part.bsx", LOGO_PART),
				("todos/logo/Logo.bsx", LOGO),
			],
			"logo/Logo.bsx",
		)
		.await
		.xmap(|props| json_ext::to_string_pretty(&props).unwrap())
		.xpect_snapshot();
	}

	const LOGO_PART: &str = r#"<!-- logo/Part.bsx: one colored part, a palette and the tone it wears in each mode -->
<Field name="palette" options={["primary", "secondary", "tertiary", "neutral", "neutral_variant", "error"]} description="The theme palette the part's color comes from"/>
<Field name="tone_light" schema="u8" max={100} label="Light tone" description="The palette tone worn in light mode, 0 darkest to 100 lightest"/>
<Field name="tone_dark" schema="u8" max={100} label="Dark tone" description="The palette tone worn in dark mode"/>"#;

	const LOGO: &str = r##"<!-- logo/Logo.bsx: every input of the beet logo, schema only -->
<Field name="framing" label="Framing">
	<Field name="rotation" schema="i64" min={-180} max={180} step={1} default={0} description="Turns the whole logo about its center, in degrees clockwise"/>
	<Field name="zoom" schema="f64" min={0.5} max={1.5} step={0.01} default={0.85} label="Zoom" description="Magnification relative to the fitted artwork"/>
</Field>
<Field name="beets" label="Beets">
	<Field name="gap" schema="f64" min={0} max={0.5} step={0.005} default={0.15} description="The channel between neighboring beets, 0 tessellates perfectly"/>
	<Field name="chamfer" schema="f64" min={0} max={0.6} step={0.005} default={0.26} description="The depth of the left and right beets' cuts, the right beet reaching this far past the grid"/>
	<Field name="identical" schema="bool" default={true} description="Ties reach to chamfer, so the three beets are identical"/>
	<Field name="reach" schema="f64" min={0} max={0.8} step={0.005} default={0.39} description="How far the left and bottom beets reach left past the grid, also the depth of the bottom beet's cuts"/>
	<Field name="round" schema="f64" min={0} max={0.2} step={0.005} default={0.04} description="Corner rounding radius"/>
</Field>
<Field name="stem" label="Stem">
	<Field name="at" schema="f64" min={0} max={1} step={0.01} default={0.55} description="Where the stem grows from, 0 to 1 down the right beet's outer edge"/>
	<Field name="depth" schema="f64" min={-0.3} max={0.6} step={0.005} default={0} description="How far inside the beet's edge the stem's two sides converge"/>
	<Field name="angle" schema="i64" min={-90} max={90} step={1} default={30} description="Rotation from square to the edge in degrees, positive turning upward"/>
	<Field name="spread" schema="u64" max={120} step={1} default={50} description="Angle between the stem's two sides, in degrees"/>
	<Field name="inner" schema="f64" min={0} max={0.6} step={0.005} default={0.04} description="Distance from the convergence point to the stem's base"/>
	<Field name="outer" schema="f64" min={0} max={1.2} step={0.005} default={0.475} description="Distance from the convergence point to the stem's shoulders"/>
	<Field name="tip" schema="f64" min={0} max={1.4} step={0.005} default={0.555} description="Distance from the convergence point to the stem's tip"/>
	<Field name="flat" schema="f64" min={0} max={1} step={0.01} default={0} description="How much of the tip is cut flat, 0 pointed, 1 square across the shoulders"/>
</Field>
<Field name="colors" label="Colors">
	<Field name="mode" options={["light", "dark", "auto"]} default="light" description="Which of each part's two tones it wears, auto following the viewer's preferred scheme"/>
	<Field name="left" document="./Part.bsx" default={{palette:"primary", tone_light:43, tone_dark:60}}/>
	<Field name="right" document="./Part.bsx" default={{palette:"primary", tone_light:65, tone_dark:90}}/>
	<Field name="bottom" document="./Part.bsx" default={{palette:"primary", tone_light:24, tone_dark:45}}/>
	<Field name="stem" document="./Part.bsx" default={{palette:"secondary", tone_light:52, tone_dark:65}}/>
	<Field name="background" document="./Part.bsx" default={{palette:"neutral", tone_light:94, tone_dark:8}}/>
	<Field name="background_opacity" schema="f64" min={0} max={1} step={0.01} default={1} description="Background opacity, 0 for transparent"/>
	<Field name="gradient" schema="i64" min={-50} max={50} step={1} default={0} description="Tones each beet shifts by from its top to its bottom, 0 for flat"/>
</Field>
<Field name="theme" label="Theme" optional description="The theme's key colors, each seeding its palette, the page's theme where absent">
	<Field name="primary" schema="org.beet.core#color" optional/>
	<Field name="secondary" schema="org.beet.core#color" optional/>
	<Field name="tertiary" schema="org.beet.core#color" optional/>
	<Field name="neutral" schema="org.beet.core#color" optional/>
	<Field name="neutral_variant" schema="org.beet.core#color" optional/>
	<Field name="error" schema="org.beet.core#color" optional/>
</Field>
<Field name="style" label="Style">
	<Field name="stroke" schema="f64" min={0} max={0.1} step={0.002} default={0} description="Outline width, 0 for solid fills"/>
	<Field name="stripes" schema="u64" max={30} step={1} default={0} description="Horizontal stripes across the whole logo, 0 for none"/>
	<Field name="stripe_fill" schema="f64" min={0.05} max={0.95} step={0.01} default={0.6} description="The filled fraction of each stripe"/>
	<Field name="padding" schema="f64" min={0} max={0.6} step={0.01} default={0.08} description="Space around the logo"/>
</Field>"##;
}
