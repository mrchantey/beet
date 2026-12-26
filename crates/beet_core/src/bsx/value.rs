//! The BSX value grammar: literals, `$` references, and spreads.
//!
//! A hand-written cursor over the value surface, beet's own grammar inspired by
//! bevy's `bsn!`: scalars, named-field structs, lists, and enums (unit, tuple
//! and struct variants), plus `$scheme:address` references, an entity
//! (`$entity:name`) or a reactive binding ([`BindingExpr`], ie `$record:count`).
//! Position decides which entry point is called:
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
	///
	/// # Errors
	/// Errors on anything after the value, ie `opacity=0.5`, which would
	/// otherwise read as the bare name `opacity`.
	pub fn parse_str(source: &str) -> Result<ValueExpr> {
		Cursor::new(source).read(parse_value_expr)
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

/// What a `$scheme:address` reference names: an entity, or a value bound
/// both ways.
enum Reference {
	/// `$entity:name`, the entity a `bx:ref` names.
	Entity(SmolStr),
	/// A reactive binding, ie `$record:count` or `$entity:slider/Slider.value`.
	Binding(BindingExpr),
	/// `$token:Name`, a token by the name markup binds it with, ie
	/// `$token:Primary`, lowering to [`DataLiteral::token`].
	Token(SmolStr),
}

/// Parse an attribute-value or text-position value: a literal or a reference.
pub(crate) fn parse_value_expr(cursor: &mut Cursor) -> Result<ValueExpr> {
	cursor.skip_ws();
	match cursor.peek() {
		Some('$') => match parse_reference(cursor)? {
			Reference::Entity(name) => ValueExpr::EntityRef(name),
			Reference::Binding(binding) => ValueExpr::Binding(binding),
			Reference::Token(name) => {
				ValueExpr::Literal(DataLiteral::token(&name))
			}
		}
		.xok(),
		_ => parse_literal(cursor).map(ValueExpr::Literal),
	}
}

/// Parse a bare-position spread `{ExampleComponent{..}}` or `{(A, B)}`. A tuple item
/// may also be a binding, eg `{(Bar{boo:"bazz"}, $entity:Bar.boo)}`.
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
				Some('$') => match parse_reference(cursor)? {
					Reference::Binding(binding) => SpreadItem::Binding(binding),
					Reference::Entity(name) => bevybail!(
						"`$entity:{name}` names an entity, and a spread binds \
						 a value, ie `$entity:{name}/Type.field`"
					),
					Reference::Token(name) => bevybail!(
						"`$token:{name}` names a token, and a spread binds a \
						 value, ie `$record:field`"
					),
				},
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

/// Parse a single literal: scalar, list, struct, enum, or a reference nested
/// in one, ie an `Entity`-typed field's `$entity:name`.
pub(crate) fn parse_literal(cursor: &mut Cursor) -> Result<DataLiteral> {
	cursor.skip_ws();
	match cursor.peek() {
		Some('"') => Ok(DataLiteral::Scalar(Value::Str(parse_string(cursor)?))),
		Some('[') => parse_list(cursor),
		Some('{') => parse_struct(cursor).map(DataLiteral::Struct),
		Some('$') => match parse_reference(cursor)? {
			Reference::Entity(name) => DataLiteral::EntityRef(name),
			Reference::Binding(binding) => {
				DataLiteral::Binding(Box::new(binding))
			}
			Reference::Token(name) => DataLiteral::token(&name),
		}
		.xok(),
		Some(ch) if ch.is_ascii_digit() || ch == '-' || ch == '+' => {
			parse_number(cursor)
		}
		Some(ch) if ch.is_alphabetic() || ch == '_' => {
			parse_ident_value(cursor)
		}
		Some('@') => bevybail!(
			"unexpected `@` in value: a reference is `$scheme:address`, ie \
			 `$record:count` or `$entity:name`, and `@` names an attribute in one, \
			 ie `$entity:name/@fill`"
		),
		other => bevybail!("unexpected character in value: {other:?}"),
	}
}

/// Parse a `$scheme:address init?` reference, the address a [`SceneAddress`]
/// relative to the scheme's root: on `$entity` a bare name or a place alone
/// names the entity, a component and field or an attribute binds it; a component and field on
/// `$res`; a field alone on `$record` and `$prop`, the whole value when bare.
fn parse_reference(cursor: &mut Cursor) -> Result<Reference> {
	cursor.eat("$");
	let scheme = cursor.take_while(|ch| ch.is_alphanumeric());
	if scheme == "token" {
		if !cursor.eat(":") {
			bevybail!(
				"expected `:` after the `$token` scheme, ie `$token:Primary`"
			);
		}
		let name = cursor.take_while(|ch| ch.is_alphanumeric() || ch == '_');
		if name.is_empty() {
			bevybail!("`$token:` names no token, ie `$token:Primary`");
		}
		return Reference::Token(name.into()).xok();
	}
	let (source, root) = match scheme {
		"record" => (BindingSource::Record, AddressRoot::Value),
		"prop" => (BindingSource::Prop, AddressRoot::Value),
		"res" => (BindingSource::Res, AddressRoot::Resources),
		"entity" => (BindingSource::Entity, AddressRoot::Entities),
		"param" => (BindingSource::Param, AddressRoot::Value),
		"user" => (BindingSource::User, AddressRoot::Entities),
		other => bevybail!(
			"unknown reference scheme `${other}`, expected `entity`, `record`, \
			 `prop`, `res`, `token`, `param` or `user`, ie `$entity:name` or \
			 `$record:count`"
		),
	};
	if !cursor.eat(":") {
		// a bare `$prop` or `$record` binds the whole value, the empty path, so
		// what follows it ends the expression
		let ends = cursor
			.rest()
			.trim_start()
			.chars()
			.next()
			.is_none_or(|ch| matches!(ch, '}' | ')' | ']' | ',' | '"'));
		if root == AddressRoot::Value && ends && source != BindingSource::Param
		{
			return Reference::Binding(BindingExpr {
				source,
				address: default(),
				init: None,
			})
			.xok();
		}
		bevybail!("expected `:` after the `${scheme}` scheme");
	}
	let written = take_address(cursor);
	// a bare name is the entity it names, never a component of this one
	if source == BindingSource::Entity
		&& !written.is_empty()
		&& !written.contains(['/', '.', '#', '@', '>', '['])
	{
		if cursor.peek() == Some('=') {
			bevybail!(
				"an `=init` is only valid on a `$record` or `$param` binding"
			);
		}
		return Reference::Entity(written.into()).xok();
	}
	// a launch param is one flag, named as a field is
	if source == BindingSource::Param && !field_name_ext::is_valid(written) {
		bevybail!(
			"`$param:{written}` names no param, a param is a field name, ie \
			 `$param:{}` for `--{}`",
			field_name_ext::nearest(written),
			field_name_ext::flag(&field_name_ext::nearest(written)),
		);
	}
	let address = SceneAddress::parse(written, root)?;
	if address.place().len() > 1 {
		bevybail!(
			"`${scheme}:{written}` takes a step `>`, and a reference never \
			 reaches into the scene an instance shows"
		);
	}
	// the nearest component is meant, and what the user set is of a field
	if source == BindingSource::User
		&& (address.entity().is_some()
			|| address.component().is_none()
			|| address.field().is_empty())
	{
		bevybail!(
			"`$user:{written}` names no field of a component, what the user set \
			 of the nearest is `$user:Type.field`, ie `$user:Theme.scheme`"
		);
	}
	// an optional `=literal` initializer, `$record` and `$param` only: a
	// record field's value until it is written, a param's when its flag is absent
	let init = if cursor.peek() == Some('=') {
		if !matches!(source, BindingSource::Record | BindingSource::Param) {
			bevybail!(
				"an `=init` is only valid on a `$record` or `$param` binding"
			);
		}
		cursor.bump();
		Some(parse_literal(cursor)?)
	} else {
		None
	};
	// a place alone is the entity itself
	if source == BindingSource::Entity
		&& address.component().is_none()
		&& address.attribute().is_none()
		&& let Some(key) = address.entity()
	{
		return Reference::Entity(key.as_str().into()).xok();
	}
	Reference::Binding(BindingExpr {
		source,
		address,
		init,
	})
	.xok()
}

/// Take the text of a reference's address: the characters an address holds,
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

/// Parse a `{ key: value, .. }` struct literal body (braces inclusive), a map's
/// key quoted where it is no identifier, ie `{"mail/send": true}`.
fn parse_struct(cursor: &mut Cursor) -> Result<Vec<(SmolStr, DataLiteral)>> {
	cursor.eat("{");
	let mut fields = Vec::new();
	loop {
		cursor.skip_ws();
		if cursor.eat("}") {
			break;
		}
		// a key may hold `-` past its first character, a kebab name as a
		// css property is, ie `{max-width:Rem(40.0)}`
		let key = match cursor.peek() {
			Some('"') => parse_string(cursor)?,
			Some(ch) if ch.is_alphanumeric() || ch == '_' => cursor
				.take_while(|ch| ch.is_alphanumeric() || ch == '_' || ch == '-')
				.into(),
			_ => SmolStr::default(),
		};
		if key.is_empty() {
			bevybail!("expected a struct field name");
		}
		cursor.skip_ws();
		if !cursor.eat(":") {
			bevybail!("expected `:` after struct field `{key}`");
		}
		let value = parse_literal(cursor)?;
		fields.push((key, value));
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
/// by enum variants and spread components/templates. A generic type's name
/// carries its arguments, `RunOn<Shaken>`, spelled as its short type path.
fn parse_named_literal(cursor: &mut Cursor) -> Result<NamedLiteral> {
	cursor.skip_ws();
	let name =
		cursor.take_while(|ch| ch.is_alphanumeric() || ch == '_' || ch == ':');
	if name.is_empty() {
		bevybail!("expected a name in spread or enum value");
	}
	let name = match cursor.peek() {
		Some('<') => format!("{name}{}", parse_generic_args(cursor)?).into(),
		_ => SmolStr::from(name),
	};
	let fields = parse_named_fields(cursor)?;
	Ok(NamedLiteral { name, fields })
}

/// Parse a balanced `<..>` argument list trailing a type name, normalized to
/// the short type path's spelling, `<A, B<C>>`, so it resolves exactly.
fn parse_generic_args(cursor: &mut Cursor) -> Result<String> {
	let mut args = String::new();
	let mut depth = 0usize;
	loop {
		match cursor.peek() {
			Some(ch @ ('<' | '(')) => {
				depth += 1;
				args.push(ch);
			}
			Some(ch @ ('>' | ')')) => {
				depth = depth.checked_sub(1).ok_or_else(|| {
					bevyhow!("unbalanced `{ch}` in generic arguments")
				})?;
				args.push(ch);
			}
			Some(',') => args.push_str(", "),
			Some(ch) if ch.is_whitespace() => {}
			Some(ch) if ch.is_alphanumeric() || ch == '_' || ch == ':' => {
				args.push(ch)
			}
			Some(ch) => {
				bevybail!("unexpected {ch:?} in generic arguments")
			}
			None => bevybail!("unclosed `<` in generic arguments"),
		}
		cursor.bump();
		if depth == 0 {
			return args.xok();
		}
	}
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

	/// A key may be a kebab name, as a css property's is.
	#[crate::test]
	fn struct_literal_kebab_key() {
		let ValueExpr::Literal(DataLiteral::Struct(fields)) =
			value("{max-width:1,row_gap:2}")
		else {
			panic!("expected struct");
		};
		fields[0].0.as_str().xpect_eq("max-width");
		fields[1].0.as_str().xpect_eq("row_gap");
	}

	/// A map's key may hold anything once quoted, ie a path.
	#[crate::test]
	fn struct_literal_quoted_key() {
		let ValueExpr::Literal(DataLiteral::Struct(fields)) =
			value(r#"{"mail/send":1,plain:2}"#)
		else {
			panic!("expected struct");
		};
		fields[0].0.as_str().xpect_eq("mail/send");
		fields[1].0.as_str().xpect_eq("plain");
	}

	/// A token reference is the text a token's value reads, in attribute
	/// position and nested in a literal alike.
	#[crate::test]
	fn token_reference() {
		value("$token:PrimaryInput")
			.xpect_eq(ValueExpr::Literal(DataLiteral::token("PrimaryInput")));
		let ValueExpr::Literal(DataLiteral::List(items)) =
			value("[$token:Primary]")
		else {
			panic!("expected list");
		};
		items[0].as_token().xpect_eq(Some("Primary"));
		parse_err("$token:").xpect_contains("names no token");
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
	fn entity_ref() {
		value("$entity:header").xpect_eq(ValueExpr::EntityRef("header".into()));
		value("$entity:0").xpect_eq(ValueExpr::EntityRef("0".into()));
		parse_literal(&mut Cursor::new("GoTo($entity:state2)"))
			.unwrap()
			.xpect_eq(DataLiteral::Enum(NamedLiteral {
				name: "GoTo".into(),
				fields: NamedFields::Tuple(vec![DataLiteral::EntityRef(
					"state2".into(),
				)]),
			}));
	}

	#[crate::test]
	fn spread_generic_instantiation() {
		let SpreadExpr::Named(named) =
			parse_spread(&mut Cursor::new("RunOn<Shaken>")).unwrap()
		else {
			panic!("expected a named spread");
		};
		named.name.as_str().xpect_eq("RunOn<Shaken>");
		let SpreadExpr::Tuple(items) = parse_spread(&mut Cursor::new(
			"(Sequence<(),()>, Pair<A,B<C>>{x:1})",
		))
		.unwrap() else {
			panic!("expected a tuple spread");
		};
		let names = items
			.iter()
			.map(|item| match item {
				SpreadItem::Named(named) => named.name.to_string(),
				SpreadItem::Binding(_) => panic!("expected a name"),
			})
			.collect::<Vec<_>>();
		names.xpect_eq(vec![
			"Sequence<(), ()>".to_string(),
			"Pair<A, B<C>>".to_string(),
		]);
		parse_spread(&mut Cursor::new("RunOn<Shaken")).xpect_err();
	}

	#[crate::test]
	fn spread_named_and_tuple() {
		let SpreadExpr::Named(named) =
			parse_spread(&mut Cursor::new("ExampleComponent{foo:\"bar\"}"))
				.unwrap()
		else {
			panic!("expected named spread");
		};
		named.name.as_str().xpect_eq("ExampleComponent");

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
		let parsed = binding("$record:count");
		parsed.source.xpect_eq(BindingSource::Record);
		parsed
			.address
			.xpect_eq(SceneAddress::of_field(FieldPath::new(["count"])));
		parsed.init.xpect_eq(None);
		address("$record:rows.[0].name").xpect_eq("rows.[0].name");
	}

	#[crate::test]
	fn doc_binding_with_init() {
		let parsed = binding("$record:user.name=\"x\"");
		parsed.address.to_string().xpect_eq("user.name");
		parsed
			.init
			.xpect_eq(Some(DataLiteral::Scalar(Value::Str("x".into()))));
		// a launch param's default, written while its flag is absent
		let parsed = binding("$param:hostname=\"example.com\"");
		parsed.source.xpect_eq(BindingSource::Param);
		parsed.address.to_string().xpect_eq("hostname");
		parsed.init.xpect_eq(Some(DataLiteral::Scalar(Value::Str(
			"example.com".into(),
		))));
	}

	/// What a user set is of one field of the nearest component.
	#[crate::test]
	fn user_binding() {
		let parsed = binding("$user:Theme.scheme");
		parsed.source.xpect_eq(BindingSource::User);
		parsed.address.xpect_eq(
			SceneAddress::of_component(AddressComponent::Named("Theme".into()))
				.with_field(FieldPath::new(["scheme"])),
		);
		for refused in [
			"$user:Theme",
			"$user:0/Theme.scheme",
			"$user:Theme.scheme=1",
		] {
			ValueExpr::parse_str(refused).xpect_err();
		}
	}

	#[crate::test]
	fn res_binding() {
		let parsed = binding("$res:RuntimeConfig.title");
		parsed.source.xpect_eq(BindingSource::Res);
		parsed.address.xpect_eq(
			SceneAddress::of_component(AddressComponent::Named(
				"RuntimeConfig".into(),
			))
			.with_field(FieldPath::new(["title"])),
		);
	}

	#[crate::test]
	fn comp_binding_on_a_named_entity() {
		let parsed = binding("$entity:myref/Bar.boo");
		parsed.source.xpect_eq(BindingSource::Entity);
		parsed.address.entity().unwrap().as_str().xpect_eq("myref");
		parsed.address.to_string().xpect_eq("myref/Bar.boo");
		address("$entity:PageRoot/DocMeta.title")
			.xpect_eq("PageRoot/DocMeta.title");
	}

	/// Text after a value is refused, never dropped.
	#[crate::test]
	fn refuses_text_after_a_value() {
		ValueExpr::parse_str(" {a:1} ").unwrap();
		ValueExpr::parse_str("opacity=0.5")
			.unwrap_err()
			.to_string()
			.xpect_contains("unexpected `=0.5`");
	}

	#[crate::test]
	fn comp_binding_nested_field() {
		let parsed = binding("$entity:Bar.style.width");
		parsed.address.place().is_empty().xpect_true();
		parsed.address.to_string().xpect_eq("Bar.style.width");
	}

	#[crate::test]
	fn comp_binding_by_def_id() {
		binding("$entity:org.beet.ui#theme.hue")
			.address
			.def()
			.unwrap()
			.as_str()
			.xpect_eq("org.beet.ui#theme");
	}

	#[crate::test]
	fn comp_binding_to_an_attribute() {
		binding("$entity:bottom/@stroke-width").address.xpect_eq(
			SceneAddress::of_attribute("stroke-width")
				.with_place([EntityKey::parse("bottom").unwrap()]),
		);
		address("$entity:@fill").xpect_eq("@fill");
		// a data key, since a value has no attributes
		address("$record:@type").xpect_eq("@type");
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
		for (input, source) in [
			("$prop", BindingSource::Prop),
			("$record", BindingSource::Record),
		] {
			let parsed = binding(input);
			parsed.source.xpect_eq(source);
			parsed.address.xpect_eq(SceneAddress::default());
		}
	}

	#[crate::test]
	fn param_binding() {
		let parsed = binding("$param:display_name");
		parsed.source.xpect_eq(BindingSource::Param);
		parsed.address.to_string().xpect_eq("display_name");
		parse_err("$param").xpect_contains("expected `:`");
		parse_err("$param:display-name")
			.xpect_contains("`$param:display_name`");
	}

	#[crate::test]
	fn prop_binding() {
		let parsed = binding("$prop:title");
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
	fn reference_errors() {
		parse_err("$bogus:x").xpect_contains("unknown reference scheme");
		parse_err("@doc:x").xpect_contains("a reference is `$scheme:address`");
		parse_err("$record count").xpect_contains("expected `:`");
		parse_err("$entity:").xpect_contains("names nothing");
		parse_err("$res:Type.field=1")
			.xpect_contains("only valid on a `$record`");
		parse_err("$entity:slider=1")
			.xpect_contains("only valid on a `$record`");
		parse_err("$res:a/Type.field").xpect_contains("names a place");
		parse_err("$entity:card>0/Bar.boo").xpect_contains("takes a step `>`");
		parse_err("$record:a..b").xpect_contains("empty field segment");
		parse_spread(&mut Cursor::new("(Bar, $entity:slider)"))
			.unwrap_err()
			.to_string()
			.xpect_contains("a spread binds a value");
	}

	#[crate::test]
	fn spread_tuple_with_binding() {
		let SpreadExpr::Tuple(items) = parse_spread(&mut Cursor::new(
			"(Bar{boo:\"bazz\"}, $entity:Bar.boo)",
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
		parsed.source.xpect_eq(BindingSource::Entity);
		parsed.address.to_string().xpect_eq("Bar.boo");
	}
}
