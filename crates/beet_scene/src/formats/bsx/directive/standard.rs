//! The standard [`BsxDirective`]s, in every [`BsxDirectives`] set.
//!
//! Each rewrites to explicit BSX naming its target type as text, so the
//! rewrite runs in a binary lacking that type, which then holds it as any
//! unregistered name:
//!
//! ```text
//! bx:scope="user"                      {FieldScope{path:"user"}}
//! bx:for="entries" bx:key="name"       {ReactiveChildren{key:"name", items:$record:entries}},
//!                                      the children wrapped in a <template>
//! bx:for="$collection:org.beet.beetmania.todo"
//!                                      {RecordRows{collection:"org.beet.beetmania.todo"}},
//!                                      the children wrapped in a <template>
//! bx:for="$folder:design/logo"         {RecordRows{folder:"design/logo"}},
//!                                      the children wrapped in a <template>
//! <p bx:if="name"/>                    <Show when=$record:name><template><p/></template></Show>
//! bx:style="decls"                     {InlineStyle{declarations:"decls"}}
//! <script bx:run>                      <script {RunScript}>
//! <script bx:event="click">            <script {OnEvent{event:"click"}}>
//! bx:onclick="src"                     a child <script bx:event="click">src</script>
//! bx:cfg="feature:infra"               {Cfg{cfg:"feature:infra"}}
//! bx:ref="name"                        the entity's key
//! ```
use crate::prelude::*;
use beet_core::prelude::*;

/// `bx:scope="user"` is `{FieldScope{path:"user"}}`: a descendant's
/// document binding reads under `user`.
#[derive(Debug, Default, Clone)]
pub struct ScopeDirective;

impl BsxDirective for ScopeDirective {
	fn pattern(&self) -> SmolStr { "bx:scope".into() }

	fn matches(&self, key: &str) -> bool { key == "bx:scope" }

	fn rewrite(&self, key: &str, element: &mut BsxElement) -> Result {
		let path = element.take_str_attribute(key)?;
		element.push_spread(SpreadItem::component("FieldScope", [(
			"path",
			DataLiteral::Scalar(Value::new(path)),
		)]));
		Ok(())
	}
}

impl Installer for ScopeDirective {
	fn install(self, app: &mut App) { BsxDirectives::register_on(app, self); }
}

/// `bx:for="entries" bx:key="name"` is
/// `{ReactiveChildren{key:"name", items:$record:entries}}` with the element's
/// children wrapped in a `<template>`, the item every row clones. A value
/// starting with `$` is a binding written whole, `bx:for="$prop"` iterating a
/// list root and `bx:for="$prop:tags"` a field of the props. `bx:key` is
/// optional and means nothing without `bx:for`.
///
/// `bx:for="$collection:org.beet.beetmania.todo"` lists a collection the entry
/// declares, `{RecordRows{collection:"org.beet.beetmania.todo"}}`, each row
/// its own record keyed by its record key, and `bx:for="$folder:design/logo"`
/// a folder of the package's documents, `{RecordRows{folder:"design/logo"}}`,
/// each row keyed by its path, so neither takes a `bx:key`. A list of both,
/// or of a folder's values, is the spread written out.
#[derive(Debug, Default, Clone)]
pub struct ForDirective;

impl ForDirective {
	const FOR: &'static str = "bx:for";
	const KEY: &'static str = "bx:key";
	const COLLECTION: &'static str = "$collection:";
	const FOLDER: &'static str = "$folder:";

	/// The children of `element` wrapped in the `<template>` each row clones.
	fn wrap_children(element: &mut BsxElement) {
		let children = core::mem::take(&mut element.children);
		element.self_closing = false;
		element.children = vec![BsxNode::Element(BsxElement::new(
			"template",
			Vec::new(),
			children,
		))];
	}
}

impl BsxDirective for ForDirective {
	fn pattern(&self) -> SmolStr { "bx:for".into() }

	fn matches(&self, key: &str) -> bool {
		key == Self::FOR || key == Self::KEY
	}

	fn rewrite(&self, _key: &str, element: &mut BsxElement) -> Result {
		if !element.attributes.iter().any(|attr| attr.key == Self::FOR) {
			bevybail!(
				"`{}` on `<{}>` keys the rows of a `{}`, and there is none",
				Self::KEY,
				element.tag,
				Self::FOR
			);
		}
		let field = element.take_str_attribute(Self::FOR)?;
		let listed = field
			.strip_prefix(Self::COLLECTION)
			.map(|collection| ("collection", collection))
			.or_else(|| {
				field
					.strip_prefix(Self::FOLDER)
					.map(|folder| ("folder", folder))
			});
		if let Some((kind, _)) = listed
			&& element.take_attribute(Self::KEY).is_some()
		{
			bevybail!(
				"`{}` on `<{}>` lists a {kind}, whose rows are keyed by what \
				 they list: drop `{}`",
				Self::FOR,
				element.tag,
				Self::KEY
			);
		}
		if let Some(("folder", folder)) = listed {
			FwdPath::new(folder).map_err(|err| {
				bevyhow!("`{}=\"{field}\"` names no folder: {err}", Self::FOR)
			})?;
			element.push_spread(SpreadItem::component("RecordRows", [(
				"folder",
				DataLiteral::Scalar(Value::new(folder)),
			)]));
			Self::wrap_children(element);
			return Ok(());
		}
		if let Some(("collection", collection)) = listed {
			Nsid::parse(collection).map_err(|err| {
				bevyhow!(
					"`{}=\"{field}\"` names no collection: {err}",
					Self::FOR
				)
			})?;
			element.push_spread(SpreadItem::component("RecordRows", [(
				"collection",
				DataLiteral::Scalar(Value::new(collection)),
			)]));
			Self::wrap_children(element);
			return Ok(());
		}
		let items = DataLiteral::Binding(Box::new(binding_of(
			Self::FOR,
			&field,
			element,
		)?));
		let key = match element.take_attribute(Self::KEY) {
			Some(AttrValue::Str(key)) => {
				Some(DataLiteral::Scalar(Value::new(key)))
			}
			Some(_) => bevybail!(
				"`{}` on `<{}>` expects a field path string, ie `{}=\"id\"`",
				Self::KEY,
				element.tag,
				Self::KEY
			),
			None => None,
		};
		element.push_spread(SpreadItem::component(
			"ReactiveChildren",
			key.map(|key| ("key", key))
				.into_iter()
				.chain([("items", items)]),
		));
		Self::wrap_children(element);
		Ok(())
	}
}

impl Installer for ForDirective {
	fn install(self, app: &mut App) { BsxDirectives::register_on(app, self); }
}

/// The binding a directive's value names: one starting with `$` written whole,
/// ie `$prop:tags`, else a field of the nearest record.
fn binding_of(
	key: &str,
	field: &str,
	element: &BsxElement,
) -> Result<BindingExpr> {
	match field.starts_with('$') {
		true => match ValueExpr::parse_str(field)? {
			ValueExpr::Binding(binding) => binding.xok(),
			_ => bevybail!(
				"`{key}=\"{field}\"` on `<{}>` is no binding, ie `$prop`",
				element.tag
			),
		},
		false => BindingExpr::record(FieldPath::parse(field)).xok(),
	}
}

/// `bx:if="name"` is `<Show when=$record:name>` around its element, the
/// element its `<template>`:
///
/// ```text
/// <p bx:if="name">Hi</p>        <Show when=$record:name><template><p>Hi</p></template></Show>
/// ```
///
/// The value names a binding as `bx:for`'s does, `bx:if="$prop:image_url"`
/// written whole. A fallback has no directive: a `<Show>` written out takes
/// one as its `<template slot="fallback">`.
#[derive(Debug, Default, Clone)]
pub struct IfDirective;

impl IfDirective {
	const IF: &'static str = "bx:if";
}

impl BsxDirective for IfDirective {
	fn pattern(&self) -> SmolStr { Self::IF.into() }

	fn matches(&self, key: &str) -> bool { key == Self::IF }

	fn rewrite(&self, key: &str, element: &mut BsxElement) -> Result {
		let field = element.take_str_attribute(key)?;
		let when = BsxAttribute::new(
			"when",
			AttrValue::Expr(ValueExpr::Binding(binding_of(
				key, &field, element,
			)?)),
		);
		let show = BsxElement::new("Show", vec![when], Vec::new())
			.with_span(element.span.clone());
		let branch = core::mem::replace(element, show);
		let span = branch.span.clone();
		element.self_closing = false;
		element.children.push(BsxNode::Element(
			BsxElement::new("template", Vec::new(), vec![BsxNode::Element(
				branch,
			)])
			.with_span(span),
		));
		Ok(())
	}
}

impl Installer for IfDirective {
	fn install(self, app: &mut App) { BsxDirectives::register_on(app, self); }
}

/// `bx:ref="name"` is the entity's key: the name `$entity:name` references it by, and
/// the anchor that survives the markup moving.
#[derive(Debug, Default, Clone)]
pub struct RefDirective;

impl BsxDirective for RefDirective {
	fn pattern(&self) -> SmolStr { "bx:ref".into() }

	fn matches(&self, key: &str) -> bool { key == "bx:ref" }

	fn rewrite(&self, key: &str, element: &mut BsxElement) -> Result {
		element.key = Some(element.take_str_attribute(key)?.into());
		Ok(())
	}
}

impl Installer for RefDirective {
	fn install(self, app: &mut App) { BsxDirectives::register_on(app, self); }
}

/// `bx:cfg="feature:infra"` is `{Cfg{cfg:"feature:infra"}}`: the element and
/// its subtree stay in the body, and a binary that does not meet the condition
/// leaves a tombstone in their place when the body spawns, see [`Cfg`].
#[derive(Debug, Default, Clone)]
pub struct CfgDirective;

impl BsxDirective for CfgDirective {
	fn pattern(&self) -> SmolStr { Cfg::DIRECTIVE.into() }

	fn matches(&self, key: &str) -> bool { key == Cfg::DIRECTIVE }

	fn rewrite(&self, key: &str, element: &mut BsxElement) -> Result {
		let condition = element.take_str_attribute(key)?;
		// answered when the body spawns, but a malformed one is the
		// document's own error
		BuildCondition::parse(&condition)
			.map_err(|err| bevyhow!("in `<{} {key}>`: {err}", element.tag))?;
		element.push_spread(SpreadItem::component("Cfg", [
			("cfg", DataLiteral::Scalar(Value::new(condition))),
			("tag", DataLiteral::Scalar(Value::new(element.tag.clone()))),
		]));
		Ok(())
	}
}

impl Installer for CfgDirective {
	fn install(self, app: &mut App) { BsxDirectives::register_on(app, self); }
}

/// `<script bx:run>` is `<script {RunScript}>`: a script run by beet, under
/// the grant a sibling `ScriptConfig` spread gives it, as opposed to a bare
/// `<script>` the browser runs on load. Only a `<script>` carries it, the one
/// element whose body is raw text.
#[derive(Debug, Default, Clone)]
pub struct RunDirective;

impl BsxDirective for RunDirective {
	fn pattern(&self) -> SmolStr { "bx:run".into() }

	fn matches(&self, key: &str) -> bool { key == "bx:run" }

	fn rewrite(&self, key: &str, element: &mut BsxElement) -> Result {
		require_script(key, element)?;
		match element.take_attribute(key) {
			Some(AttrValue::Flag) => {}
			_ => bevybail!("`{key}` is a flag, ie `<script {key}>`"),
		}
		element.push_spread(SpreadItem::component("RunScript", []));
		Ok(())
	}
}

impl Installer for RunDirective {
	fn install(self, app: &mut App) { BsxDirectives::register_on(app, self); }
}

/// `<script bx:event="click">` is `<script {OnEvent{event:"click"}}>`: a
/// script beet runs when the event reaches the element it is a child of.
/// `OnEvent` requires `RunScript`, so no `bx:run` is needed beside it.
#[derive(Debug, Default, Clone)]
pub struct EventDirective;

impl BsxDirective for EventDirective {
	fn pattern(&self) -> SmolStr { "bx:event".into() }

	fn matches(&self, key: &str) -> bool { key == "bx:event" }

	fn rewrite(&self, key: &str, element: &mut BsxElement) -> Result {
		require_script(key, element)?;
		let event = element.take_str_attribute(key)?;
		element.push_spread(SpreadItem::component("OnEvent", [(
			"event",
			DataLiteral::Scalar(Value::new(event)),
		)]));
		Ok(())
	}
}

impl Installer for EventDirective {
	fn install(self, app: &mut App) { BsxDirectives::register_on(app, self); }
}

/// Refuse a script directive on any element but `<script>`, the one whose
/// body reads as raw text, so a script's braces never parse as BSX.
fn require_script(key: &str, element: &BsxElement) -> Result {
	match element.tag.as_str() {
		"script" => Ok(()),
		tag => bevybail!(
			"`{key}` declares a `<script>` beet runs, and is on `<{tag}>`"
		),
	}
}

/// `bx:on<event>="src"` is a child `<script bx:event="<event>">` holding
/// `src`, one directive for every event: the event name is data, so a new
/// event needs no rebuild, and the plugin owning the event runs the script
/// when it reaches the element.
#[derive(Debug, Default, Clone)]
pub struct OnEventDirective;

impl OnEventDirective {
	const PREFIX: &'static str = "bx:on";
}

impl BsxDirective for OnEventDirective {
	fn pattern(&self) -> SmolStr { "bx:on<event>".into() }

	fn matches(&self, key: &str) -> bool {
		key.len() > Self::PREFIX.len() && key.starts_with(Self::PREFIX)
	}

	fn rewrite(&self, key: &str, element: &mut BsxElement) -> Result {
		let source = element.take_attribute(key);
		let Some(AttrValue::Str(source)) = source else {
			bevybail!(
				"`{key}` expects a script string, ie \
				 `{key}=\"target.with_field('count', count => count + 1)\"`"
			);
		};
		let event = &key[Self::PREFIX.len()..];
		element.self_closing = false;
		element.children.push(BsxNode::Element(BsxElement::new(
			"script",
			vec![BsxAttribute::new("bx:event", AttrValue::Str(event.into()))],
			vec![BsxNode::Text(source.into())],
		)));
		Ok(())
	}
}

impl Installer for OnEventDirective {
	fn install(self, app: &mut App) { BsxDirectives::register_on(app, self); }
}

/// `bx:style="decls"` is `{InlineStyle{declarations:"decls"}}`: the
/// element's own declarations, stored on it and outranking every rule, as an
/// html `style` attribute's do. `InlineStyle` lives where the style types do
/// (`beet_ui`), so a binary without it holds the name as unregistered.
#[derive(Debug, Default, Clone)]
pub struct StyleDirective;

impl BsxDirective for StyleDirective {
	fn pattern(&self) -> SmolStr { "bx:style".into() }

	fn matches(&self, key: &str) -> bool { key == "bx:style" }

	fn rewrite(&self, key: &str, element: &mut BsxElement) -> Result {
		let declarations = element.take_str_attribute(key)?;
		element.push_spread(SpreadItem::component("InlineStyle", [(
			"declarations",
			DataLiteral::Scalar(Value::new(declarations)),
		)]));
		Ok(())
	}
}

impl Installer for StyleDirective {
	fn install(self, app: &mut App) { BsxDirectives::register_on(app, self); }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// `markup` with its directives rewritten.
	fn rewritten(markup: &str) -> Vec<BsxNode> {
		let mut nodes = parsed(markup);
		BsxDirectives::default().rewrite(&mut nodes).unwrap();
		nodes
	}

	/// The error rewriting `markup` refuses with.
	fn rewrite_error(markup: &str) -> String {
		BsxDirectives::default()
			.rewrite(&mut parsed(markup))
			.unwrap_err()
			.to_string()
	}

	/// `markup` parsed as written.
	fn parsed(markup: &str) -> Vec<BsxNode> {
		BsxNode::parse_document(markup, &BsxParseConfig::bsx()).unwrap()
	}

	#[beet_core::test]
	fn scope_is_a_document_scope() {
		rewritten(r#"<div bx:scope="user"/>"#)
			.xpect_eq(parsed(r#"<div {FieldScope{path:"user"}}/>"#));
	}

	#[beet_core::test]
	fn for_wraps_its_children_in_a_template() {
		rewritten(r#"<ul bx:key="name" bx:for="entries"><li>x</li></ul>"#)
			.xpect_eq(parsed(
				r#"<ul {ReactiveChildren{key:"name", items:$record:entries}}><template><li>x</li></template></ul>"#,
			));
		rewritten(r#"<ul bx:for="entries"><li>x</li></ul>"#).xpect_eq(parsed(
			r#"<ul {ReactiveChildren{items:$record:entries}}><template><li>x</li></template></ul>"#,
		));
	}

	#[beet_core::test]
	fn bx_if_lowers_to_show() {
		rewritten(r#"<p bx:if="name">Hi</p>"#).xpect_eq(parsed(
			r#"<Show when=$record:name><template><p>Hi</p></template></Show>"#,
		));
		// a binding written whole, and the element's other directives
		// rewritten inside its template
		rewritten(r#"<img bx:if="$prop:image_url" bx:style="width=Full"/>"#)
			.xpect_eq(parsed(
				r#"<Show when=$prop:image_url><template><img {InlineStyle{declarations:"width=Full"}}/></template></Show>"#,
			));
	}

	#[beet_core::test]
	fn an_event_is_a_script_child() {
		rewritten(r#"<button bx:onclick="go()">+</button>"#).xpect_eq(parsed(
			r#"<button>+<script {OnEvent{event:"click"}}>go()</script></button>"#,
		));
	}

	#[beet_core::test]
	fn run_is_a_run_script() {
		rewritten(r#"<script bx:run>go()</script>"#)
			.xpect_eq(parsed(r#"<script {RunScript}>go()</script>"#));
	}

	#[beet_core::test]
	fn event_is_an_on_event() {
		rewritten(r#"<script bx:event="click">go()</script>"#).xpect_eq(
			parsed(r#"<script {OnEvent{event:"click"}}>go()</script>"#),
		);
	}

	/// A script directive is refused on any element but `<script>`.
	#[beet_core::test]
	fn script_directives_need_a_script() {
		for markup in [r#"<div bx:run/>"#, r#"<div bx:event="click"/>"#] {
			rewrite_error(markup).xpect_contains("is on `<div>`");
		}
	}

	#[beet_core::test]
	fn style_is_an_inline_style() {
		rewritten(r#"<div bx:style="display=Flex"/>"#).xpect_eq(parsed(
			r#"<div {InlineStyle{declarations:"display=Flex"}}/>"#,
		));
	}

	/// A rewrite's output is rewritten in turn, so a directive inside a
	/// `bx:for`'s template still applies.
	#[beet_core::test]
	fn rewrites_nest() {
		rewritten(r#"<ul bx:for="items"><li bx:scope="a"/></ul>"#).xpect_eq(
			parsed(
				r#"<ul {ReactiveChildren{items:$record:items}}><template><li {FieldScope{path:"a"}}/></template></ul>"#,
			),
		);
	}

	#[beet_core::test]
	fn an_unmatched_key_refuses_the_document() {
		rewrite_error(r#"<div bx:slot="x"/>"#)
			.xpect_contains("`bx:slot` on `<div>`")
			.xpect_contains("`bx:on<event>`");
	}

	#[beet_core::test]
	fn a_key_without_its_for_refuses() {
		rewrite_error(r#"<ul bx:key="id"/>"#).xpect_contains("there is none");
	}

	#[beet_core::test]
	fn cfg_is_a_component_and_ref_a_key() {
		let mut explicit =
			parsed(r#"<div {Cfg{cfg:"feature:x", tag:"div"}}/>"#);
		if let BsxNode::Element(element) = &mut explicit[0] {
			element.key = Some("a".into());
		}
		rewritten(r#"<div bx:ref="a" bx:cfg="feature:x"/>"#).xpect_eq(explicit);
		// a malformed condition is the document's own error
		rewrite_error(r#"<div bx:cfg="nope"/>"#);
	}

	/// A directive installed last shadows a standard one for the keys it
	/// matches, and installing it creates the registry it lands in.
	#[beet_core::test]
	fn a_downstream_directive_shadows_a_standard_one() {
		#[derive(Clone)]
		struct Upper;
		impl BsxDirective for Upper {
			fn pattern(&self) -> SmolStr { "bx:scope".into() }
			fn matches(&self, key: &str) -> bool { key == "bx:scope" }
			fn rewrite(&self, key: &str, element: &mut BsxElement) -> Result {
				let path = element.take_str_attribute(key)?;
				element.attributes.push(BsxAttribute::new(
					"data-scope",
					AttrValue::Str(path.to_uppercase()),
				));
				Ok(())
			}
		}
		impl Installer for Upper {
			fn install(self, app: &mut App) {
				BsxDirectives::register_on(app, self);
			}
		}
		let mut app = App::new();
		app.install(Upper);
		let mut nodes = parsed(r#"<div bx:scope="user" bx:onclick="go()"/>"#);
		BsxDirectives::of(&DocParsers::of(app.world()))
			.rewrite(&mut nodes)
			.unwrap();
		nodes.xpect_eq(parsed(
			r#"<div data-scope="USER"><script {OnEvent{event:"click"}}>go()</script></div>"#,
		));
	}
}
