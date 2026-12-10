//! The BSX value grammar: literals, `@` bindings, `$` references, and spreads.
//!
//! A hand-written cursor over the value surface, beet's own grammar inspired by
//! bevy's `bsn!`: scalars, named-field structs, lists, and enums (unit, tuple
//! and struct variants), plus `@source:path` reactive bindings
//! ([`BindingExpr`]) and `$entity` references. Position decides which entry
//! point is called:
//! [`parse_value_expr`] for attribute-value and text position, [`parse_spread`]
//! for bare-child position. Both share the literal grammar ([`parse_literal`]).

use super::ast::*;
use super::cursor::Cursor;
use crate::prelude::*;
use alloc::boxed::Box;
use core::ops::Range;

impl ValueExpr {
	/// Parse an attribute-value or text-position value expression from a string,
	/// the entry a non-cursor caller (eg the markdown front-end) uses for a
	/// `{..}` block.
	pub fn parse_str(source: &str) -> Result<ValueExpr> {
		parse_value_expr(&mut Cursor::new(source))
	}

	/// Parse the value expression the `range` of `source` is, an error placed
	/// in the whole of it.
	pub fn parse_within(
		source: &str,
		range: Range<usize>,
	) -> Result<ValueExpr> {
		Cursor::within(source, range).read(parse_value_expr)
	}
}

/// Parse an attribute-value or text-position value: a literal or a reference.
pub(crate) fn parse_value_expr(cursor: &mut Cursor) -> Result<ValueExpr> {
	cursor.skip_ws();
	match cursor.peek() {
		Some('#') => bevybail!(
			"the `#field` syntax was removed, use `@doc:field` (init form `@doc:field=0`)"
		),
		Some('$') => parse_entity_ref(cursor),
		Some('@') => parse_binding(cursor).map(ValueExpr::Binding),
		_ => parse_literal(cursor).map(ValueExpr::Literal),
	}
}

/// Parse a bare-position spread `{MyComponent{..}}` or `{(A, B)}`. A tuple item
/// may also be an `@` binding, eg `{(Bar{boo:"bazz"}, @comp:Bar.boo)}`.
pub(crate) fn parse_spread(cursor: &mut Cursor) -> Result<SpreadExpr> {
	cursor.skip_ws();
	if cursor.peek() == Some('(') {
		cursor.bump();
		let mut items = Vec::new();
		loop {
			cursor.skip_ws();
			if cursor.eat(")") {
				break;
			}
			items.push(match cursor.peek() {
				Some('@') => parse_binding(cursor).map(SpreadItem::Binding)?,
				_ => parse_named_literal(cursor).map(SpreadItem::Named)?,
			});
			cursor.skip_ws();
			if !cursor.eat(",") && cursor.peek() != Some(')') {
				bevybail!("expected `,` or `)` in spread tuple");
			}
		}
		Ok(SpreadExpr::Tuple(items))
	} else {
		parse_named_literal(cursor).map(SpreadExpr::Named)
	}
}

/// Parse a single literal: scalar, list, struct, or enum.
pub(crate) fn parse_literal(cursor: &mut Cursor) -> Result<DataLiteral> {
	cursor.skip_ws();
	match cursor.peek() {
		Some('"') => Ok(DataLiteral::Scalar(Value::Str(parse_string(cursor)?))),
		Some('[') => parse_list(cursor),
		Some('{') => parse_struct(cursor).map(DataLiteral::Struct),
		// a binding nested in a literal, an `Instance`'s bound prop
		Some('@') => parse_binding(cursor)
			.map(Box::new)
			.map(DataLiteral::Binding),
		Some('$') => {
			// a `$name` entity reference nested in a literal (eg a spread field).
			cursor.eat("$");
			let name =
				cursor.take_while(|ch| ch.is_alphanumeric() || ch == '_');
			if name.is_empty() {
				bevybail!("expected an entity name after `$`");
			}
			Ok(DataLiteral::EntityRef(name.into()))
		}
		Some(ch) if ch.is_ascii_digit() || ch == '-' || ch == '+' => {
			parse_number(cursor)
		}
		Some(ch) if ch.is_alphabetic() || ch == '_' => {
			parse_ident_value(cursor)
		}
		other => bevybail!("unexpected character in value: {other:?}"),
	}
}

/// Parse an `@source:address init?` binding, the address a [`SceneAddress`]
/// relative to the source: a component and field, or an attribute, on `@comp`
/// (a place naming a `bx:ref` or reserved entity before a `/`), a component
/// and field on `@res`, a field
/// alone on `@doc` and `@prop`, the whole value when bare.
pub(crate) fn parse_binding(cursor: &mut Cursor) -> Result<BindingExpr> {
	cursor.eat("@");
	let source_name = cursor.take_while(|ch| ch.is_alphanumeric());
	let (source, root) = match source_name {
		"doc" => (BindingSource::Doc, AddressRoot::Value),
		"res" => (BindingSource::Res, AddressRoot::Resources),
		"comp" => (BindingSource::Comp, AddressRoot::Document),
		"prop" => (BindingSource::Prop, AddressRoot::Value),
		"entity" => {
			cursor.eat(":");
			let written = take_address(cursor);
			let spelled = written
				.split_once("::")
				.map(|(name, path)| format!("@comp:{name}/{path}"))
				.unwrap_or_else(|| "@comp:Name/Type.field".into());
			bevybail!(
				"`@entity:{written}` was removed, write `{spelled}`, the \
				 entity's name then `/`"
			)
		}
		other => bevybail!(
			"unknown binding source `@{other}`, expected `doc`, `res`, `comp` or `prop`"
		),
	};
	if !cursor.eat(":") {
		// a bare `@prop` or `@doc` binds the whole value, the empty path, so
		// what follows it ends the expression
		let ends = cursor
			.rest()
			.trim_start()
			.chars()
			.next()
			.is_none_or(|ch| matches!(ch, '}' | ')' | ']' | ',' | '"'));
		if root == AddressRoot::Value && ends {
			return BindingExpr {
				source,
				address: default(),
				init: None,
			}
			.xok();
		}
		bevybail!("expected `:` after the `@{source_name}` binding source");
	}
	let written = take_address(cursor);
	let address = SceneAddress::parse(written, root)?;
	if address.place().len() > 1 {
		bevybail!(
			"`@{source_name}:{written}` takes a step `>`, and a binding never \
			 reaches into the scene an instance shows"
		);
	}
	if root == AddressRoot::Document
		&& address.component().is_none()
		&& address.attribute().is_none()
	{
		bevybail!(
			"`@comp:{written}` names no component or attribute, ie \
			 `@comp:Type.field`, `@comp:Name/Type.field` or `@comp:Name/@fill`"
		);
	}
	// an optional `=literal` initializer, `@doc` only.
	let init = if cursor.peek() == Some('=') {
		if source != BindingSource::Doc {
			bevybail!("an `=init` is only valid on `@doc` bindings");
		}
		cursor.bump();
		Some(parse_literal(cursor)?)
	} else {
		None
	};
	BindingExpr {
		source,
		address,
		init,
	}
	.xok()
}

/// Take the text of a binding's address: the characters an address holds,
/// a `[` and `]` only around an index, so a list's closing `]` ends it.
fn take_address<'a>(cursor: &mut Cursor<'a>) -> &'a str {
	let start = cursor.offset();
	let mut index = false;
	while let Some(ch) = cursor.peek() {
		match ch {
			'[' if !index => index = true,
			']' if index => index = false,
			ch if ch.is_alphanumeric()
				|| matches!(
					ch,
					'_' | '-' | '.' | '/' | '>' | '#' | ':' | '@'
				) => {}
			_ => break,
		}
		cursor.bump();
	}
	cursor.slice(start, cursor.offset())
}

/// Parse a `$name` entity reference.
fn parse_entity_ref(cursor: &mut Cursor) -> Result<ValueExpr> {
	cursor.eat("$");
	let name = cursor.take_while(|ch| ch.is_alphanumeric() || ch == '_');
	if name.is_empty() {
		bevybail!("expected an entity name after `$`");
	}
	Ok(ValueExpr::EntityRef(name.into()))
}

/// Parse a double-quoted string with the common escapes.
fn parse_string(cursor: &mut Cursor) -> Result<SmolStr> {
	cursor.eat("\"");
	let mut out = String::new();
	while let Some(ch) = cursor.bump() {
		match ch {
			'"' => return Ok(out.into()),
			'\\' => match cursor.bump() {
				Some('n') => out.push('\n'),
				Some('t') => out.push('\t'),
				Some('r') => out.push('\r'),
				Some('"') => out.push('"'),
				Some('\\') => out.push('\\'),
				Some(other) => out.push(other),
				None => bevybail!("unterminated string escape"),
			},
			other => out.push(other),
		}
	}
	bevybail!("unterminated string literal")
}

/// Parse a number literal as the natural [`Value`] kind by its text.
fn parse_number(cursor: &mut Cursor) -> Result<DataLiteral> {
	let text =
		cursor.take_while(|ch| {
			ch.is_ascii_digit()
				|| ch == '-' || ch == '+'
				|| ch == '.' || ch == 'e'
				|| ch == 'E'
		});
	let value =
		if text.contains('.') || text.contains('e') || text.contains('E') {
			Value::Float(text.parse()?)
		} else if let Ok(uint) = text.parse::<u64>() {
			Value::Uint(uint)
		} else {
			Value::Int(text.parse()?)
		};
	Ok(DataLiteral::Scalar(value))
}

/// Parse a `[a, b, c]` list literal.
fn parse_list(cursor: &mut Cursor) -> Result<DataLiteral> {
	cursor.eat("[");
	let mut items = Vec::new();
	loop {
		cursor.skip_ws();
		if cursor.eat("]") {
			break;
		}
		items.push(parse_literal(cursor)?);
		cursor.skip_ws();
		if !cursor.eat(",") && cursor.peek() != Some(']') {
			bevybail!("expected `,` or `]` in list");
		}
	}
	Ok(DataLiteral::List(items))
}

/// Parse a `{ key: value, .. }` struct literal body (braces inclusive).
fn parse_struct(cursor: &mut Cursor) -> Result<Vec<(SmolStr, DataLiteral)>> {
	cursor.eat("{");
	let mut fields = Vec::new();
	loop {
		cursor.skip_ws();
		if cursor.eat("}") {
			break;
		}
		let key = cursor.take_while(|ch| ch.is_alphanumeric() || ch == '_');
		if key.is_empty() {
			bevybail!("expected a struct field name");
		}
		cursor.skip_ws();
		if !cursor.eat(":") {
			bevybail!("expected `:` after struct field `{key}`");
		}
		let value = parse_literal(cursor)?;
		fields.push((key.into(), value));
		cursor.skip_ws();
		if !cursor.eat(",") && cursor.peek() != Some('}') {
			bevybail!("expected `,` or `}}` in struct");
		}
	}
	Ok(fields)
}

/// Parse an identifier-led value: `true`/`false`, or an enum/typed name with
/// optional unit/tuple/struct fields.
fn parse_ident_value(cursor: &mut Cursor) -> Result<DataLiteral> {
	let ident =
		cursor.take_while(|ch| ch.is_alphanumeric() || ch == '_' || ch == ':');
	match ident {
		"true" => return Ok(DataLiteral::Scalar(Value::Bool(true))),
		"false" => return Ok(DataLiteral::Scalar(Value::Bool(false))),
		// an explicit null, never the string `"null"`
		"null" => return Ok(DataLiteral::Scalar(Value::Null)),
		_ => {}
	}
	let fields = parse_named_fields(cursor)?;
	Ok(DataLiteral::Enum(NamedLiteral {
		name: ident.into(),
		fields,
	}))
}

/// Parse a named literal `Name`, `Name(..)`, or `Name { .. }`, the form shared
/// by enum variants and spread components/templates.
fn parse_named_literal(cursor: &mut Cursor) -> Result<NamedLiteral> {
	cursor.skip_ws();
	let name =
		cursor.take_while(|ch| ch.is_alphanumeric() || ch == '_' || ch == ':');
	if name.is_empty() {
		bevybail!("expected a name in spread or enum value");
	}
	let fields = parse_named_fields(cursor)?;
	Ok(NamedLiteral {
		name: name.into(),
		fields,
	})
}

/// Parse the fields trailing a name: nothing (unit), `(..)` (tuple), or `{..}`
/// (struct). Shared by spread/enum values and the tag-position literal parser
/// (the tag name is read by the markup parser, the fields here).
pub(crate) fn parse_named_fields(cursor: &mut Cursor) -> Result<NamedFields> {
	match cursor.peek() {
		Some('(') => {
			cursor.bump();
			let mut items = Vec::new();
			loop {
				cursor.skip_ws();
				if cursor.eat(")") {
					break;
				}
				items.push(parse_literal(cursor)?);
				cursor.skip_ws();
				if !cursor.eat(",") && cursor.peek() != Some(')') {
					bevybail!("expected `,` or `)` in tuple value");
				}
			}
			Ok(NamedFields::Tuple(items))
		}
		Some('{') => parse_struct(cursor).map(NamedFields::Struct),
		_ => Ok(NamedFields::Unit),
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn value(input: &str) -> ValueExpr {
		parse_value_expr(&mut Cursor::new(input)).unwrap()
	}

	#[crate::test]
	fn scalars() {
		value("42")
			.xpect_eq(ValueExpr::Literal(DataLiteral::Scalar(Value::Uint(42))));
		value("-3")
			.xpect_eq(ValueExpr::Literal(DataLiteral::Scalar(Value::Int(-3))));
		value("2.5").xpect_eq(ValueExpr::Literal(DataLiteral::Scalar(
			Value::Float(2.5),
		)));
		value("\"hi\"").xpect_eq(ValueExpr::Literal(DataLiteral::Scalar(
			Value::Str("hi".into()),
		)));
		value("true").xpect_eq(ValueExpr::Literal(DataLiteral::Scalar(
			Value::Bool(true),
		)));
	}

	#[crate::test]
	fn struct_literal() {
		let ValueExpr::Literal(DataLiteral::Struct(fields)) =
			value("{x:0,y:2}")
		else {
			panic!("expected struct");
		};
		fields.len().xpect_eq(2);
		fields[0].0.as_str().xpect_eq("x");
	}

	#[crate::test]
	fn list_literal() {
		let ValueExpr::Literal(DataLiteral::List(items)) = value("[1,2,3]")
		else {
			panic!("expected list");
		};
		items.len().xpect_eq(3);
	}

	#[crate::test]
	fn enum_variant() {
		let ValueExpr::Literal(DataLiteral::Enum(named)) = value("Center")
		else {
			panic!("expected enum");
		};
		named.name.as_str().xpect_eq("Center");
		named.fields.xpect_eq(NamedFields::Unit);
	}

	#[crate::test]
	fn removed_field_ref_syntax_errors() {
		parse_err("#count").xpect_contains("use `@doc:field`");
		parse_err("#user.name=\"x\"").xpect_contains("removed");
	}

	#[crate::test]
	fn entity_ref() {
		value("$header").xpect_eq(ValueExpr::EntityRef("header".into()));
	}

	#[crate::test]
	fn spread_named_and_tuple() {
		let SpreadExpr::Named(named) =
			parse_spread(&mut Cursor::new("MyComponent{foo:\"bar\"}")).unwrap()
		else {
			panic!("expected named spread");
		};
		named.name.as_str().xpect_eq("MyComponent");

		let SpreadExpr::Tuple(items) =
			parse_spread(&mut Cursor::new("(A, B)")).unwrap()
		else {
			panic!("expected tuple spread");
		};
		items.len().xpect_eq(2);
	}

	/// Shorthand for the parsed [`BindingExpr`] of a binding source string.
	fn binding(input: &str) -> BindingExpr {
		let ValueExpr::Binding(binding) = value(input) else {
			panic!("expected binding for `{input}`");
		};
		binding
	}

	/// The address a binding parsed to, as text.
	fn address(input: &str) -> String { binding(input).address.to_string() }

	#[crate::test]
	fn doc_binding() {
		let parsed = binding("@doc:count");
		parsed.source.xpect_eq(BindingSource::Doc);
		parsed
			.address
			.xpect_eq(SceneAddress::of_field(FieldPath::new(["count"])));
		parsed.init.xpect_eq(None);
		address("@doc:rows.[0].name").xpect_eq("rows.[0].name");
	}

	#[crate::test]
	fn doc_binding_with_init() {
		let parsed = binding("@doc:user.name=\"x\"");
		parsed.address.to_string().xpect_eq("user.name");
		parsed
			.init
			.xpect_eq(Some(DataLiteral::Scalar(Value::Str("x".into()))));
	}

	#[crate::test]
	fn res_binding() {
		let parsed = binding("@res:PackageConfig.title");
		parsed.source.xpect_eq(BindingSource::Res);
		parsed.address.xpect_eq(
			SceneAddress::of_component(AddressComponent::Named(
				"PackageConfig".into(),
			))
			.with_field(FieldPath::new(["title"])),
		);
	}

	#[crate::test]
	fn comp_binding_on_a_named_entity() {
		let parsed = binding("@comp:myref/Bar.boo");
		parsed.source.xpect_eq(BindingSource::Comp);
		parsed.address.entity().unwrap().as_str().xpect_eq("myref");
		parsed.address.to_string().xpect_eq("myref/Bar.boo");
		address("@comp:PageRoot/DocMeta.title")
			.xpect_eq("PageRoot/DocMeta.title");
	}

	#[crate::test]
	fn comp_binding_nested_field() {
		let parsed = binding("@comp:Bar.style.width");
		parsed.address.place().is_empty().xpect_true();
		parsed.address.to_string().xpect_eq("Bar.style.width");
	}

	#[crate::test]
	fn comp_binding_by_def_id() {
		binding("@comp:org.beet.ui#theme.hue")
			.address
			.def()
			.unwrap()
			.as_str()
			.xpect_eq("org.beet.ui#theme");
	}

	#[crate::test]
	fn comp_binding_to_an_attribute() {
		binding("@comp:bottom/@stroke-width").address.xpect_eq(
			SceneAddress::of_attribute("stroke-width")
				.with_place([EntityKey::parse("bottom").unwrap()]),
		);
		address("@comp:@fill").xpect_eq("@fill");
		// a data key, since a value has no attributes
		address("@doc:@type").xpect_eq("@type");
	}

	#[crate::test]
	fn null_is_null() {
		parse_literal(&mut Cursor::new("null"))
			.unwrap()
			.xpect_eq(DataLiteral::Scalar(Value::Null));
		parse_literal(&mut Cursor::new("{title:null}"))
			.unwrap()
			.xpect_eq(DataLiteral::Struct(vec![(
				"title".into(),
				DataLiteral::Scalar(Value::Null),
			)]));
	}

	#[crate::test]
	fn bare_bindings_read_the_whole_value() {
		for (input, source) in
			[("@prop", BindingSource::Prop), ("@doc", BindingSource::Doc)]
		{
			let parsed = binding(input);
			parsed.source.xpect_eq(source);
			parsed.address.xpect_eq(SceneAddress::default());
		}
	}

	#[crate::test]
	fn prop_binding() {
		let parsed = binding("@prop:title");
		parsed.source.xpect_eq(BindingSource::Prop);
		parsed.address.to_string().xpect_eq("title");
	}

	/// Shorthand for the parse error of a value source string.
	fn parse_err(input: &str) -> String {
		parse_value_expr(&mut Cursor::new(input))
			.unwrap_err()
			.to_string()
	}

	#[crate::test]
	fn binding_errors() {
		parse_err("@bogus:x").xpect_contains("unknown binding source");
		parse_err("@doc count").xpect_contains("expected `:`");
		parse_err("@comp:").xpect_contains("names nothing");
		parse_err("@res:Type.field=1").xpect_contains("only valid on `@doc`");
		parse_err("@res:a/Type.field").xpect_contains("names a place");
		parse_err("@comp:0").xpect_contains("names no component");
		parse_err("@comp:card>0/Bar.boo").xpect_contains("takes a step `>`");
		parse_err("@doc:a..b").xpect_contains("empty field segment");
		parse_err("@entity:slider::Slider.value")
			.xpect_contains("was removed")
			.xpect_contains("`@comp:slider/Slider.value`");
	}

	#[crate::test]
	fn spread_tuple_with_binding() {
		let SpreadExpr::Tuple(items) = parse_spread(&mut Cursor::new(
			"(Bar{boo:\"bazz\"}, @comp:Bar.boo)",
		))
		.unwrap() else {
			panic!("expected tuple spread");
		};
		items.len().xpect_eq(2);
		let SpreadItem::Named(named) = &items[0] else {
			panic!("expected named item");
		};
		named.name.as_str().xpect_eq("Bar");
		let SpreadItem::Binding(parsed) = &items[1] else {
			panic!("expected binding item");
		};
		parsed.source.xpect_eq(BindingSource::Comp);
		parsed.address.to_string().xpect_eq("Bar.boo");
	}
}
