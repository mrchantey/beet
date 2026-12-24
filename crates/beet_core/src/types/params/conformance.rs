//! The request param codec's conformance: every row of the table the
//! contract was settled by, on the CLI and query transports, then the
//! reflected params types the resolution reads into.

use crate::prelude::*;
use bevy::reflect::FromReflect;
use bevy::reflect::Typed;
use core::time::Duration;

/// The fixture schema, every field with its default.
fn fixture() -> ParamContract {
	let field = NamedFieldSchema::new;
	let param = |field: NamedFieldSchema| ParamField::new(field).unwrap();
	let string = || ValueSchema::String(default());
	let optional = |schema| ValueSchema::Optional(Box::new(schema));
	let list = |item| {
		ValueSchema::List(ListSchema {
			item: Box::new(item),
			..default()
		})
	};
	let object = |fields| {
		ValueSchema::Struct(StructSchema {
			fields,
			..default()
		})
	};
	let unit = |name: &str| VariantSchema {
		name: name.into(),
		payload: None,
	};
	ParamContract::new([
		param(field("name", string())).with_default("beet"),
		ParamField::of_type::<u32>("count")
			.unwrap()
			.with_short('c')
			.with_default(3),
		param(field("ratio", optional(ValueSchema::F64(default()))).optional()),
		param(field("label", optional(string())).optional()).with_default("hi"),
		param(field("verbose", ValueSchema::Bool(default())))
			.with_default(false),
		param(field("tags", list(string()))).with_default(value!(["a"])),
		param(field(
			"mode",
			ValueSchema::Enum(EnumSchema {
				variants: vec![unit("Auto"), unit("Light"), unit("Dark")],
				..default()
			}),
		))
		.with_default("Auto"),
		param(field(
			"stem",
			object(vec![
				field("height", ValueSchema::F64(default()))
					.with_on_missing(OnMissing::Default(value!(0.5))),
				field("width", ValueSchema::U64(default()))
					.optional()
					.with_on_missing(OnMissing::Default(value!(2))),
			]),
		))
		.with_default(value!({ "height": 0.5, "width": 2 })),
		param(
			field(
				"frame",
				optional(object(vec![
					field("w", ValueSchema::U64(default()))
						.with_on_missing(OnMissing::Default(value!(1))),
				])),
			)
			.optional(),
		),
		param(field("grid", list(list(ValueSchema::U64(default())))))
			.with_default(value!([])),
		param(field("rows", list(object(vec![field("id", string())]))))
			.with_default(value!([])),
		param(field("extra", ValueSchema::Any).optional()),
		ParamField::of_type::<Duration>("when")
			.unwrap()
			.with_default("1s"),
		param(
			field(
				"password",
				optional(ValueSchema::String(
					StringSchema::default().sensitive().with(
						StringConstraint::MaxLength {
							value: 8,
							behavior: ConstraintBehavior::Error,
						},
					),
				)),
			)
			.optional(),
		),
		ParamField::of_type::<u32>("stroke_width")
			.unwrap()
			.with_default(1),
	])
}

/// The fixture's defaults, what a request with no params resolves to.
fn defaults() -> Map {
	resolve_params(&fixture(), &RequestParams::new()).unwrap()
}

/// `params` resolved under `contract`.
fn resolve_params(
	contract: &ParamContract,
	params: &RequestParams,
) -> Result<Map, ParamError> {
	contract
		.resolver()
		.resolve(params)
		.map(|resolution| resolution.value)
}

/// `args` resolved under `contract` on both transports, which must agree:
/// the CLI argv, and its occurrences written as a query and read back.
fn resolve_in(contract: &ParamContract, args: &str) -> Result<Map, ParamError> {
	let params = CliArgs::parse(args).params;
	let query = RequestParams::parse_query(&params.to_query());
	query.clone().xpect_eq(params.clone());
	let cli = resolve_params(contract, &params);
	resolve_params(contract, &query).xpect_eq(cli.clone());
	cli
}

/// `args` resolved under the fixture.
fn resolve(args: &str) -> Result<Map, ParamError> {
	resolve_in(&fixture(), args)
}

/// The defaults with `changes` written over them.
fn changed(changes: Value) -> Map {
	let mut map = defaults();
	for (key, value) in changes.as_map().unwrap().0.iter() {
		map.insert(key.clone(), value.clone());
	}
	map
}

/// Expect `args` to resolve to the defaults changed by `changes`.
fn expect(args: &str, changes: Value) {
	resolve(args).unwrap().xpect_eq(changed(changes));
}

/// Expect `args` to fail with a message holding `fragment`.
fn refuse(args: &str, fragment: &str) -> String {
	resolve(args)
		.unwrap_err()
		.to_string()
		.xpect_contains(fragment)
		.clone()
}

#[crate::test]
fn strings() {
	// 1 to 5
	expect("--name=x", value!({ "name": "x" }));
	expect("--name=", value!({ "name": "" }));
	refuse("--name", "`--name` (occurrence 1, `--name`) needs a value");
	expect("--name=null", value!({ "name": "null" }));
	expect("--name={}", value!({ "name": "{}" }));
	expect("--name=[]", value!({ "name": "[]" }));
	expect(r#"--name:='"x"'"#, value!({ "name": "x" }));
}

#[crate::test]
fn null_and_removal() {
	// 6 to 10
	refuse("--name:=null", "`name` is not nullable");
	// a removal reverts a field to the default it declares
	expect("--name=x --name:=", value!({}));
	expect("--label:=null", value!({ "label": null }));
	expect("--label=null", value!({ "label": "null" }));
	expect("--label=x --label:=", value!({}));
	// and makes one declaring none absent, refused where it is required
	expect("--ratio=0.5 --ratio:=", value!({}));
	let count =
		ParamContract::new([ParamField::of_type::<u32>("count").unwrap()]);
	resolve_in(&count, "--count=4 --count:=")
		.unwrap_err()
		.to_string()
		.xpect_contains("cannot remove `count`, it is required");
}

#[crate::test]
fn integers() {
	// 11 to 13
	expect("--count=4 --count=5", value!({ "count": 5 }));
	expect("--count=4 -c=5", value!({ "count": 5 }));
	refuse("--count=x --count=5", "(occurrence 1, `--count=x`)");
	for args in ["--count=4.0", "--count=-1", "--count=+4", "--count=0x10"] {
		refuse(args, "expected an unsigned integer");
	}
	// a leading space survives only quoted, and is refused all the same
	resolve_params(
		&fixture(),
		&RequestParams::new().with("count", ParamInput::Text(" 4".into())),
	)
	.unwrap_err()
	.to_string()
	.xpect_contains("expected an unsigned integer");
	// a range the integer cannot hold
	refuse("--count=4294967296", "`u32` holds");
}

#[crate::test]
fn floats() {
	// 14, exactly
	expect("--ratio=0.1", value!({ "ratio": 0.1 }));
	refuse("--ratio=NaN", "expected a number");
	refuse("--ratio=inf", "expected a number");
}

#[crate::test]
fn bools() {
	// 15 to 17
	expect("--verbose", value!({ "verbose": true }));
	expect("--verbose=true", value!({ "verbose": true }));
	expect("--verbose --verbose=false", value!({ "verbose": false }));
	refuse("--verbose=yes", "expected `true` or `false`");
	refuse("--verbose=", "expected `true` or `false`");
	refuse("--verbose=1", "expected `true` or `false`");
}

#[crate::test]
fn lists() {
	// 18 to 25
	expect("--tags=b --tags=c", value!({ "tags": ["b", "c"] }));
	expect(
		"--tags=red --tags=blue --tags=[] --tags=green",
		value!({ "tags": ["green"] }),
	);
	expect("--tags=[]", value!({ "tags": [] }));
	expect(r#"--tags='["x","[y]"]'"#, value!({ "tags": ["x", "[y]"] }));
	expect("--tags={}", value!({ "tags": ["{}"] }));
	refuse("--tags=[y", "an item opening with `[` goes inside the list");
	refuse(
		r#"--tags:='"x"'"#,
		"`tags` is a list, the JSON form is an array",
	);
	expect("--tags=[] --tags=x", value!({ "tags": ["x"] }));
}

#[crate::test]
fn enums() {
	// 26, 27
	expect("--mode=dark", value!({ "mode": "Dark" }));
	expect("--mode=Dark", value!({ "mode": "Dark" }));
	refuse("--mode=dim", "expected one of: Auto, Light, Dark");
	// a repeat is last wins
	expect("--mode=dark --mode=light", value!({ "mode": "Light" }));
}

#[crate::test]
fn dotted_paths() {
	// 28 to 36
	expect(
		"--stem.height=0.8",
		value!({ "stem": { "height": 0.8, "width": 2 } }),
	);
	expect(
		r#"--stem.height=0.8 --stem='{"width":4}'"#,
		value!({ "stem": { "height": 0.5, "width": 4 } }),
	);
	expect(
		r#"--stem='{"width":4}' --stem.height=0.8"#,
		value!({ "stem": { "height": 0.8, "width": 4 } }),
	);
	expect("--stem.width=4 --stem.width:=", value!({}));
	expect("--stem.height=0.8 --stem.height:=", value!({}));
	refuse("--stem.bogus=1", "`stem` has no field `bogus`");
	refuse("--stem.wdith=1", "did you mean `width`?");
	refuse(
		"--stem.height.x=1",
		"`stem.height` is a number and has no field `x`",
	);
	refuse(
		"--stem=0.8",
		"pass `stem` as a JSON object, or set its fields",
	);
	refuse(
		r#"--stem='{"height":"x"}'"#,
		"at `stem.height`: expected a number",
	);
}

#[crate::test]
fn optional_parents() {
	// 37 to 39
	expect("--frame.w=2", value!({ "frame": { "w": 2 } }));
	refuse(
		"--frame:=null --frame.w=2",
		"`frame` is null, set it whole first",
	);
	expect("--frame.w=2 --frame:=null", value!({ "frame": null }));
}

#[crate::test]
fn nested_lists() {
	// 40 to 44
	expect("--grid=[[1,2],[3]]", value!({ "grid": [[1, 2], [3]] }));
	expect("--grid=[[1]] --grid=[[2]]", value!({ "grid": [[2]] }));
	refuse("--grid=1", "`grid`'s items are lists, pass `grid` whole");
	expect(
		r#"--rows='{"id":"a"}' --rows='{"id":"b"}'"#,
		value!({ "rows": [{ "id": "a" }, { "id": "b" }] }),
	);
	refuse("--rows.id=a", "`rows` is a list and has no field `id`");
}

#[crate::test]
fn any_values() {
	// 45, 46
	expect("--extra=5", value!({ "extra": "5" }));
	expect("--extra:=5", value!({ "extra": 5 }));
	expect(r#"--extra='{"a":1}'"#, value!({ "extra": { "a": 1 } }));
}

#[crate::test]
fn literal_parsers() {
	// 47, 48
	expect("--when=30s", value!({ "when": "30s" }));
	expect(r#"--when:='"30s"'"#, value!({ "when": "30s" }));
	refuse("--when=30", "invalid duration");
}

#[crate::test]
fn sensitive_values() {
	// 49, never echoed
	refuse("--password=muchtoolong", "`--password=***`")
		.xnot()
		.xpect_contains("muchtoolong");
	expect("--password=short", value!({ "password": "short" }));
}

#[crate::test]
fn spellings() {
	// 50, 52 and 53; 51 is a strict url space's, its pattern's refusal
	expect(
		"--stroke-width=2 --stroke_width=3",
		value!({ "stroke_width": 3 }),
	);
	resolve("--nmae=x").unwrap().xpect_eq(defaults());
	refuse(
		"--name x",
		"`--name` (occurrence 1, `--name`) needs a value",
	);
}

#[crate::test]
fn query_decoding() {
	// 55, 56
	let query = |query: &str| {
		resolve_params(&fixture(), &RequestParams::parse_query(query)).unwrap()
	};
	query("name=a+b").xpect_eq(changed(value!({ "name": "a b" })));
	query("name=a%2Bb").xpect_eq(changed(value!({ "name": "a+b" })));
	query("name=%C3%A9").xpect_eq(changed(value!({ "name": "é" })));
	query("verbose").xpect_eq(changed(value!({ "verbose": true })));
	query("stem.height=0.8&stem=%7B%22width%22:4%7D")
		.xpect_eq(changed(value!({ "stem": { "height": 0.5, "width": 4 } })));
}

/// Every occurrence is checked, and every problem reported in occurrence
/// order rather than the first alone.
#[crate::test]
fn collects_every_problem_in_order() {
	let message = refuse("--count=x --name --mode=dim", "occurrence 1");
	let lines = message.lines().collect::<Vec<_>>();
	lines.len().xpect_eq(3);
	lines[0].xpect_contains("--count=x");
	lines[1].xpect_contains("--name");
	lines[2].xpect_contains("--mode=dim");
}

/// Named params stay object shaped: a root scalar or list is one named
/// param.
#[crate::test]
fn root_inputs() {
	// 57 to 62
	let count = ParamContract::new([ParamField::of_type::<u32>("count")
		.unwrap()
		.with_default(3)]);
	resolve_in(&count, "--count=4")
		.unwrap()
		.xpect_eq(value!({ "count": 4 }).as_map().unwrap().clone());
	resolve_in(&count, "")
		.unwrap()
		.xpect_eq(value!({ "count": 3 }).as_map().unwrap().clone());
	resolve_in(&count, "--count:=null")
		.unwrap_err()
		.to_string()
		.xpect_contains("`count` is not nullable");
	let tags = ParamContract::new([ParamField::new(NamedFieldSchema::new(
		"tags",
		ValueSchema::of::<Vec<String>>(),
	))
	.unwrap()]);
	resolve_params(&tags, &RequestParams::parse_query("tags=a&tags=b"))
		.unwrap()
		.xpect_eq(value!({ "tags": ["a", "b"] }).as_map().unwrap().clone());
	resolve_params(&tags, &RequestParams::parse_query("tags=[]"))
		.unwrap()
		.xpect_eq(value!({ "tags": [] }).as_map().unwrap().clone());
	let logo = ParamContract::new([ParamField::new(NamedFieldSchema::new(
		"logo",
		fixture().struct_schema().xmap(ValueSchema::Struct),
	))
	.unwrap()]);
	let logo = resolve_params(
		&logo,
		&RequestParams::parse_query("logo.stem.height=0.8"),
	)
	.unwrap();
	logo["logo"]["stem"]
		.clone()
		.xpect_eq(value!({ "height": 0.8, "width": 2 }));
	logo["logo"]["name"].clone().xpect_eq(value!("beet"));
}

/// The encoder writes a value as its changes from the defaults, and those
/// read back as the value exactly.
#[crate::test]
fn round_trips() {
	// 63 to 71
	let contract = fixture();
	let round_trip = |value: Map, encoded: &str| {
		let params = contract.encode(&value);
		params.to_query().xpect_eq(encoded);
		resolve_params(&contract, &RequestParams::parse_query(encoded))
			.unwrap()
			.xpect_eq(value);
	};
	round_trip(defaults(), "");
	round_trip(
		changed(value!({
			"count": 4,
			"tags": ["b"],
			"stem": { "height": 0.8, "width": 2 },
		})),
		"count=4&tags=b&stem.height=0.8",
	);
	round_trip(
		changed(value!({ "tags": [], "frame": null })),
		"tags=%5B%5D&frame:=null",
	);
	round_trip(
		changed(value!({ "tags": ["[x]"] })),
		"tags=%5B%22%5Bx%5D%22%5D",
	);
	round_trip(
		changed(value!({ "frame": { "w": 1 } })),
		"frame=%7B%22w%22:1%7D",
	);
	round_trip(changed(value!({ "ratio": 0.25 })), "ratio=0.25");
	// a value lacking a field declaring a default reads that default
	let mut lacking = defaults();
	lacking.remove("label");
	contract.encode(&lacking).to_query().xpect_eq("");
	// one declaring none, beneath a default holding it, is removed
	let stem = ParamContract::new([ParamField::new(NamedFieldSchema::new(
		"stem",
		ValueSchema::Struct(StructSchema {
			fields: vec![
				NamedFieldSchema::new("height", ValueSchema::F64(default()))
					.optional(),
			],
			..default()
		}),
	))
	.unwrap()
	.with_default(value!({ "height": 0.5 }))]);
	let lacking = value!({ "stem": {} }).as_map().unwrap().clone();
	stem.encode(&lacking).to_query().xpect_eq("stem.height:=");
	resolve_params(&stem, &RequestParams::parse_query("stem.height:="))
		.unwrap()
		.xpect_eq(lacking);
	round_trip(changed(value!({ "name": "a&b=c#d" })), "name=a%26b%3Dc%23d");
	// the root inputs, under their keys
	let count = ParamContract::new([ParamField::of_type::<u32>("count")
		.unwrap()
		.with_default(3)]);
	count
		.encode(value!({ "count": 4 }).as_map().unwrap())
		.to_query()
		.xpect_eq("count=4");
	let tags = ParamContract::new([
		ParamField::of_type::<Vec<String>>("tags").unwrap()
	]);
	tags.encode(value!({ "tags": ["a", "b"] }).as_map().unwrap())
		.to_query()
		.xpect_eq("tags=a&tags=b");
}

/// A leaf whose type's `LiteralParser` formats writes that text rather than
/// its JSON, and reads back as the value exactly.
#[crate::test]
fn encodes_a_formatted_leaf() {
	let contract = fixture();
	let value = changed(value!({ "when": "30s" }));
	contract.encode(&value).to_query().xpect_eq("when=30s");
	resolve_params(&contract, &RequestParams::parse_query("when=30s"))
		.unwrap()
		.xpect_eq(value);
	// a duration's stored form, its serde `{secs, nanos}`, writes the same
	#[cfg(feature = "serde")]
	contract
		.encode(&changed(value!({ "when": { "secs": 30, "nanos": 0 } })))
		.to_query()
		.xpect_eq("when=30s");
}

/// A nested field declared from data as a named type, ie a document's
/// color, writes its type's text form, as the resolver reads it.
#[cfg(all(feature = "bevy_color", feature = "serde"))]
#[crate::test]
fn encodes_a_nested_named_type() {
	let accent = NamedFieldSchema::new(
		"accent",
		ValueSchema::Ref(SchemaRef::Name(ValueSchema::COLOR.into())),
	);
	let style = NamedFieldSchema::new(
		"style",
		ValueSchema::Struct(StructSchema {
			fields: vec![accent],
			..default()
		}),
	);
	let contract = ParamContract::new([ParamField::new(style).unwrap()])
		.with_named_types(&bevy::reflect::TypeRegistry::new());
	let base = value!({ "style": { "accent": "#000000" } });
	let value = value!({ "style": { "accent": {
		"Srgba": { "red": 1.0, "green": 0.0, "blue": 0.0, "alpha": 1.0 }
	} } });
	contract
		.encode_from(value.as_map().unwrap(), base.as_map().unwrap())
		.to_argv()
		.xpect_eq(vec!["--style.accent=#ff0000".to_string()]);
}

/// A capture is its own source: it assigns its param, a greedy one's
/// segments in order, and the request cannot also set it.
#[crate::test]
fn captures() {
	let contract = ParamContract::new([
		ParamField::of_type::<String>("id").unwrap(),
		ParamField::of_type::<Vec<String>>("segments").unwrap(),
		ParamField::of_type::<FwdPath>("entry").unwrap(),
	]);
	let mut captures = PathCaptures::new();
	captures.push("id", [SmolStr::new("7")]);
	captures.push("segments", ["a".into(), "b".into()]);
	captures.push("entry", ["docs".into(), "plan.md".into()]);
	let resolve = |args: &str| {
		contract
			.resolver()
			.with_captures(&captures)
			.resolve(&CliArgs::parse(args).params)
	};
	resolve("").unwrap().value.xpect_eq(
		value!({ "id": "7", "segments": ["a", "b"], "entry": "docs/plan.md" })
			.as_map()
			.unwrap()
			.clone(),
	);
	resolve("--id=8")
		.unwrap_err()
		.to_string()
		.xpect_contains("`id` is captured from the path");
}

/// REGRESSION: a newtype's own parser refuses what breaks its invariant, a
/// capture's or a flag's, so the caller is told rather than the build failing.
#[crate::test]
fn a_newtype_parses_as_itself() {
	let contract = ParamContract::new([
		ParamField::of_type::<Option<FwdPath>>("entry").unwrap(),
	]);
	let mut captures = PathCaptures::new();
	captures.push("entry", ["..".into(), "plan.md".into()]);
	contract
		.resolver()
		.with_captures(&captures)
		.resolve(&default())
		.unwrap_err()
		.to_string()
		.xpect_contains("climbs out");
	contract
		.resolver()
		.resolve(&CliArgs::parse("--entry=../plan.md").params)
		.unwrap_err()
		.to_string()
		.xpect_contains("climbs out");
}

/// The fixture pinning `mode` at its root and `stem.height` beneath an input.
fn pinned() -> ParamContract {
	let mut contract = fixture();
	contract = ParamContract::new(
		contract
			.fields()
			.iter()
			.filter(|field| field.key() != "mode")
			.cloned(),
	)
	.with_pin(["mode"], "Dark")
	.with_pin(["stem", "height"], 0.9);
	contract
}

#[crate::test]
fn pins() {
	let contract = pinned();
	let resolved = resolve_in(&contract, "--stem.width=4").unwrap();
	resolved.get("mode").unwrap().xpect_eq(Value::str("Dark"));
	resolved
		.get("stem")
		.unwrap()
		.clone()
		.xpect_eq(value!({ "height": 0.9, "width": 4 }));
	// at a pin, beneath it, or above it, never unknown
	contract.declares("mode").xpect_true();
	resolve_in(&contract, "--mode=Light")
		.unwrap_err()
		.to_string()
		.xpect_contains("`--mode` is pinned");
	resolve_in(&contract, "--stem.height=0.1")
		.unwrap_err()
		.to_string()
		.xpect_contains("`--stem.height` is pinned");
	resolve_in(&contract, r#"--stem={"height":0.1}"#)
		.unwrap_err()
		.to_string()
		.xpect_contains("`--stem` would overwrite `--stem.height`");
	// a link never writes what the contract pins
	contract
		.encode(&resolved)
		.to_query()
		.xpect_eq("stem.width=4");
}

#[crate::test]
fn typed_body() {
	let body = value!({ "name": "body", "tags": ["x"] });
	let resolve = |args: &str| {
		fixture()
			.resolver()
			.with_body(body.as_map().unwrap().clone())
			.resolve(&CliArgs::parse(args).params)
			.map(|resolution| resolution.value)
	};
	// the occurrences override the body, a list it supplies appended to
	resolve("--tags=y")
		.unwrap()
		.xpect_eq(changed(value!({ "name": "body", "tags": ["x", "y"] })));
	resolve("--name=x")
		.unwrap()
		.xpect_eq(changed(value!({ "name": "x", "tags": ["x"] })));
}

// ── reflected params types ──────────────────────────────────────────

#[derive(Debug, PartialEq, Reflect)]
struct Params {
	name: String,
	verbose: bool,
	tags: Vec<String>,
	limit: Option<u32>,
}

/// `args` read into `T`.
fn parse<T: FromReflect + Typed>(args: &str) -> Result<T> {
	CliArgs::parse(args).params.parse()
}

/// The [`ParamError`] reading `args` into `T` fails with.
fn param_error<T: FromReflect + Typed>(args: &str) -> ParamError {
	parse::<T>(args)
		.err()
		.unwrap()
		.downcast_ref::<ParamError>()
		.cloned()
		.unwrap()
}

/// Each kind reads its argv shape, and an absent optional kind takes its
/// empty form with no `Default` on the type.
#[crate::test]
fn reads_each_kind() {
	parse::<Params>("--name=x --verbose --tags=a --tags=b --limit=3")
		.unwrap()
		.xpect_eq(Params {
			name: "x".into(),
			verbose: true,
			tags: vec!["a".into(), "b".into()],
			limit: Some(3),
		});
	parse::<Params>("--name=x").unwrap().xpect_eq(Params {
		name: "x".into(),
		verbose: false,
		tags: Vec::new(),
		limit: None,
	});
	param_error::<Params>("").xpect_eq(ParamError::missing("name"));
}

/// An `Option<T>` separates unset from set to the type's default, and a
/// bare key keeps a flag's shape through it.
#[crate::test]
fn optional_leaves() {
	#[derive(Debug, PartialEq, Reflect)]
	struct Knobs {
		port: Option<u16>,
		tls: Option<bool>,
	}
	parse::<Knobs>("--port=0 --tls").unwrap().xpect_eq(Knobs {
		port: Some(0),
		tls: Some(true),
	});
	parse::<Knobs>("").unwrap().xpect_eq(Knobs {
		port: None,
		tls: None,
	});
	param_error::<Knobs>("--port=nope")
		.to_string()
		.xpect_contains("invalid param `--port`")
		.xpect_contains("expected an unsigned integer");
	param_error::<Knobs>("--port=70000")
		.to_string()
		.xpect_contains("`u16` holds");
}

/// A leaf parses through its type's `LiteralParser`, so a domain type
/// authors here exactly as in markup.
#[crate::test]
fn domain_leaves() {
	#[derive(Debug, PartialEq, Reflect)]
	struct Domain {
		timeout: Duration,
		store: Option<StoreUri>,
	}
	parse::<Domain>("--timeout=30s --store=s3://bucket")
		.unwrap()
		.xpect_eq(Domain {
			timeout: Duration::from_secs(30),
			store: Some(StoreUri::parse("s3://bucket").unwrap()),
		});
	param_error::<Domain>("--timeout=30")
		.to_string()
		.xpect_contains("invalid duration");
}

/// A unit enum is named by its variant, case insensitively, and a repeat is
/// last wins.
#[crate::test]
fn unit_enum_leaves() {
	#[derive(Debug, Default, PartialEq, Reflect)]
	enum Format {
		#[default]
		Table,
		Jsonl,
	}
	#[derive(Debug, PartialEq, Reflect)]
	struct Output {
		format: Format,
		fallback: Option<Format>,
	}
	parse::<Output>("--format=jsonl --fallback=TABLE --format=table")
		.unwrap()
		.xpect_eq(Output {
			format: Format::Table,
			fallback: Some(Format::Table),
		});
	param_error::<Output>("--format=csv")
		.to_string()
		.xpect_contains("expected one of: Table, Jsonl");
}

/// A nested struct is a dotted group, and a flattened one lifts its fields
/// into the parent's keys.
#[crate::test]
fn nested_structs() {
	#[derive(Debug, PartialEq, Reflect)]
	struct Database {
		host: String,
		port: Option<u16>,
		verbose: bool,
	}
	#[derive(Debug, PartialEq, Reflect)]
	struct Markdown {
		frontmatter: bool,
	}
	#[derive(Debug, PartialEq, Reflect)]
	struct Config {
		app_name: String,
		database: Database,
		#[reflect(@ParamOptions::flatten())]
		markdown: Markdown,
	}
	parse::<Config>("--app-name=app --database.host=db --frontmatter")
		.unwrap()
		.xpect_eq(Config {
			app_name: "app".into(),
			database: Database {
				host: "db".into(),
				port: None,
				verbose: false,
			},
			markdown: Markdown { frontmatter: true },
		});
	param_error::<Config>("--app-name=app --database.port=1")
		.to_string()
		.xpect_contains("missing required param `--database.host`");
	param_error::<Config>("--app-name=app")
		.to_string()
		.xpect_contains("missing required param `--database`");
}

/// A flattened group of only optional fields no param sets reads as each
/// field absent, as does one nested, rather than failing the whole read.
#[crate::test]
fn unset_optional_groups() {
	#[derive(Debug, PartialEq, Reflect)]
	struct Width {
		cols: Option<u32>,
	}
	#[derive(Debug, PartialEq, Reflect)]
	struct Render {
		root: Option<String>,
		#[reflect(@ParamOptions::flatten())]
		width: Width,
		nested: Width,
	}
	parse::<Render>("").unwrap().xpect_eq(Render {
		root: None,
		width: Width { cols: None },
		nested: Width { cols: None },
	});
	parse::<Render>("--cols=80")
		.unwrap()
		.width
		.xpect_eq(Width { cols: Some(80) });
}

/// A single-field newtype is transparent, alone or as a list item.
#[crate::test]
fn newtypes_are_transparent() {
	#[derive(Debug, PartialEq, Reflect)]
	struct NewtypeLabel(String);
	#[derive(Debug, PartialEq, Reflect)]
	struct Newtypes {
		label: NewtypeLabel,
		labels: Vec<NewtypeLabel>,
	}
	parse::<Newtypes>("--label=x --labels=a --labels=b")
		.unwrap()
		.xpect_eq(Newtypes {
			label: NewtypeLabel("x".into()),
			labels: vec![NewtypeLabel("a".into()), NewtypeLabel("b".into())],
		});
}

/// A short alias is read, in occurrence order with the long key.
#[crate::test]
fn short_aliases() {
	#[derive(Debug, PartialEq, Reflect)]
	struct Fix {
		#[reflect(@ParamOptions::short('f'))]
		fix: bool,
	}
	parse::<Fix>("-f").unwrap().fix.xpect_true();
	parse::<Fix>("-f --fix=false").unwrap().fix.xpect_false();
}

/// The `--` tail reads into a `nested_args` list, in order.
#[crate::test]
fn nested_args() {
	// 54
	#[derive(Debug, PartialEq, Reflect)]
	struct Run {
		nested_args: Vec<String>,
	}
	parse::<Run>("run -- a --b")
		.unwrap()
		.nested_args
		.xpect_eq(vec!["a".to_string(), "--b".into()]);
}

/// A type with no authored form is the route author's error, never a
/// caller's [`ParamError`].
#[crate::test]
fn an_unreadable_type_is_the_authors() {
	#[derive(Debug, Clone, Reflect)]
	#[reflect(opaque)]
	struct Opaque;
	#[derive(Debug, Reflect)]
	#[allow(dead_code)]
	struct Holder {
		value: Option<Opaque>,
	}
	let err = parse::<Holder>("--value=x").unwrap_err();
	err.downcast_ref::<ParamError>().xpect_none();
	err.to_string().xpect_contains("Opaque");
}

/// A [`Value`] param keeps the structure its JSON text spells and reads any
/// other text as written.
#[crate::test]
fn value_params() {
	#[derive(Debug, Reflect)]
	struct Put {
		row: Value,
	}
	parse::<Put>(r#"--row='{"id":"a","tags":["x"]}'"#)
		.unwrap()
		.row
		.xpect_eq(value!({ "id": "a", "tags": ["x"] }));
	parse::<Put>("--row=plain")
		.unwrap()
		.row
		.xpect_eq(Value::str("plain"));
	parse::<Put>("--row:=5").unwrap().row.xpect_eq(value!(5));
}

/// Applying writes only what the request names over a base with its own
/// values, so an absent required field is no error there.
#[crate::test]
fn apply_over_a_base() {
	#[derive(Debug, PartialEq, Reflect)]
	struct ApplyConfig {
		host: String,
		port: u16,
		enabled: bool,
		tags: Vec<String>,
		timeout: Duration,
		limit: Option<u32>,
	}
	let mut base = ApplyConfig {
		host: "preset".into(),
		port: 8080,
		enabled: true,
		tags: vec!["a".into(), "b".into()],
		timeout: Duration::from_secs(5),
		limit: Some(3),
	};
	CliArgs::parse("--host=localhost --tags=c --limit:=")
		.params
		.apply(&mut base)
		.unwrap();
	base.xpect_eq(ApplyConfig {
		host: "localhost".into(),
		port: 8080,
		enabled: true,
		// a request's first item starts a fresh list
		tags: vec!["c".into()],
		timeout: Duration::from_secs(5),
		limit: None,
	});
}
