//! BSX: one hand-written recursive-descent cursor parser whose
//! disabled-surface configuration is exactly HTML, and the lowering of its
//! syntax tree to a [`SceneBody`].
//!
//! BSX is the full grammar (uppercase resolution, the value grammar, `bx:`
//! directives); HTML is BSX with that surface disabled. The parser is
//! XML-inspired markup, not "an HTML subset": one grammar, with HTML the markup
//! it accepts when the extra surface is switched off. A document becomes a
//! [`BsxNode`] syntax tree ([`BsxNode::parse_document`], where a tool that edits
//! markup stops), its directives are rewritten, and the result lowers to the
//! scene body every other format reads to. No world is touched until that body
//! spawns: [`BsxParser`] is a [`DocParser`] like any other.
//!
//! Internal split, one directory per stage: source text to syntax tree is
//! `beet_core`'s (the cursor, the markup parser, the value grammar), so a
//! crate below this one reads markup without lowering it, syntax tree to
//! explicit syntax tree in `directive` (every `bx:` directive rewritten away),
//! syntax tree to scene body in `lower` (with prop-schema verification), and
//! authored literal to the value it holds in the crate's `literal` module,
//! which every authored format shares.
//!
//! # Syntax
//!
//! Lowercase tags are HTML [`Element`]s; attributes become attribute child
//! entities; text becomes a [`Value`]. A `{..}` block in text position is the
//! value grammar: a `{literal}` lowers to a [`Value`], a `{$scheme:address}`
//! binding to its reactive sync components. `<script>` and `<style>` read
//! their body as raw text, HTML's own rule. Every tag but a void one, ie `<br>`,
//! is closed by its own name, and one that is not refuses the document at the
//! line to mend ([`OpenTag`]), where HTML lets a `</p>` be left out: a tag here
//! may be a route or a server, which a missing close would move into another.
//! A `<!--` with no `-->` is refused alike, or it would take all that follows.
//! An uppercase tag or a spread
//! nothing is registered under is not an error:
//! it is held with its value in the entity's [`Unregistered`] and, for
//! a tag, builds its children anyway, so a lean binary loads the same document
//! shape a full one does and only its behavior is missing.
//!
//! [`bx:cfg`](BuildCondition) is the one directive that breaks that last
//! sentence, deliberately: it lowers to a [`Cfg`], and a subtree whose condition
//! is unmet is pruned from the body as it spawns, so an excluded branch has no
//! shape to load. Structure stays universal by default because an inert entity
//! costs nothing; a node that performs an EFFECT as it builds (an [`Instance`]
//! reading a file) has no inert form, and `bx:cfg` is how such a branch is kept
//! out of a build that must not run it. It leaves a [`CfgExcluded`] tombstone,
//! so an excluded route still reports why it is missing rather than 404ing.
//! Asserting the same condition instead of applying it is
//! [`RequireCfg`], which refuses the whole load.
//!
//! ## Values
//!
//! An attribute value has one spelling. A quoted value is a string
//! (`name="Ada"`). An unquoted value is the value grammar, read as one
//! balanced value, so whitespace, `>` and `/>` end it only outside a bracket
//! or a string:
//!
//! ```text
//! min=1  always=true  align=Center      a scalar or a unit variant
//! features=["web_ui", "atproto"]        a list
//! filter=GlobFilter{exclude:["a/**"]}   a named, tuple or enum literal,
//! fill=Rgb(1, 2, 3)                     ie a struct or tuple variant
//! value=$record:level                   a reference, its address read on
//! value=$entity:slider/Slider.value/>   past a `/` up to the `/>`
//! props={title:"Hi"}                    a struct or map
//! rules={"mail/send":Ask}               a map, a key that is no name quoted
//! ```
//!
//! In markup a `{..}` escapes into a value: in text a block is one
//! (`{$record:name}`), and in an attribute list a bare `{..}` is a spread
//! (`{Comp}`, `{(A, B)}`). After `=` the value is already there, so it is
//! never braced and a `{..}` is a struct: braces around another value are
//! refused with the spelling to write (`min={1}` is `min=1`), as is a value
//! leaving a bracket open, and an HTML unquoted string is refused whole
//! (`charset=utf-8` is quoted). The HTML and XML dialects read none of this.
//! Mdx embeds BSX and reads all of it, while markdown embeds HTML, its
//! unquoted values strings (`BsxFragmentToken`).
//!
//! ## The head
//!
//! An entity's tag is its **head**. A tag is no second spelling of a spread:
//! it names the entity's key (`0/Route.1`, to which a spread adds nothing),
//! takes attribute syntax as its fields, bindings included
//! (`<Dial value=$record:level/>`), and owns the children, which a template
//! or an [`Instance`] slots, a [`HoldChildren`] type holds and a
//! [`FromElement`] type reads whole. A spread rides on the entity the head
//! made. A lowercase tag is the head `Element("div")`, so each pair below
//! lowers to the same components, differing only in its key (`div.0`,
//! `Entity.0`):
//!
//! ```text
//! <div/>                            <Entity {Element("div")}/>
//! <Route path="a" {HelpHandler}/>   <Entity {(Route{path:"a"}, HelpHandler)}/>
//! ```
//!
//! `<Entity>` is the headless tag: an entity whose components are all
//! spreads, rendering no element. It is the tag for a group carrying
//! spreads, directives and children
//! (`<Entity bx:cfg="feature:atproto">..</Entity>`), or for a document root
//! carrying metadata (`<Entity {DocMeta{title:"Blog"}}>..</Entity>`), never a
//! `<div>`, which paints as a box. Since only its tag lowers a type that
//! reads its element, a [`HoldChildren`] type or an [`Instance`] in a spread
//! is refused with the tag to write. A directive keeps `bx:` on every tag,
//! `<Entity>` included, since a component tag's bare attributes are its
//! fields, which a bare `ref` or `key` would collide with.
//!
//! ## Entities and keys
//!
//! A document whose one root is an element is that element: its components are
//! the spawned root's, and its spreads the document's metadata. Any other
//! document (several roots, text beside an element) is a bare root holding them.
//! Each entity of the body is keyed by where it sits (`0/section.0/p.1`, minted as
//! the `lower` module docs state), so the same markup always keys the same.
//! `bx:ref="name"` replaces the key with `name`, which `$entity:name` then
//! references from anywhere in the document, before or after. Since a key is
//! part of an address, a ref name is an identifier, `[A-Za-z][A-Za-z0-9_]*`.
//! A kept patch survives a sibling of its entity's tag written above it by a
//! ref name alone, since a minted key counts that tag and is renumbered
//! ([`EntityKey::positional_step`]).
//!
//! ## References
//!
//! A reference has one escape, `$`, then a scheme saying where to look and an
//! address saying what, a [`SceneAddress`] relative to the scheme, as a url
//! is a scheme then a path. `@` marks an attribute within an address, as
//! markup keys one (`bottom/@fill`). An address ending at an entity names it,
//! once, since an entity never changes; one ending at a value binds it, all
//! interpolation being reactive:
//!
//! ```text
//! entity  = "$entity" ":" name         the entity, ie {GoTo($entity:state2)}
//! binding = "$record" ":" field init?  | "$prop" ":" field
//!         | "$record" | "$prop"          the whole value
//!         | "$res"  ":" component [ "." field ]
//!         | "$entity" ":" [ name "/" ] component [ "." field ]
//!         | "$entity" ":" [ name "/" ] "@" attribute
//!         | "$param" ":" key init?
//! component = the type as markup names it, ie Slider, or its def id, ie org.beet.ui#theme
//! field     = a field path, eg count, user.name or rows.[0].name
//! key       = a field name, eg filter or display_name
//! init      = "=" literal             record or param, eg {$record:count=0}
//! ```
//!
//! - `$record:` the nearest [`Record`], a [`FieldRef`], the `=init` the
//!   field's default. With none in reach it is an inline record on the root
//!   of the document the binding is written in, so two instances of one
//!   document hold two, and a slot child's is its author's. One made so is in
//!   reach of its own document alone, an authored `{Record}` of every
//!   document beneath it. Where a `UserTableStore` is designated what its
//!   user sets over the default is stored by the record's place, read back on
//!   the next build (a reload, a restart); in a
//!   list's row template, which has no place, one no record reaches is
//!   refused at compile. A `{Record{id:"<collection>/<key>"}}` names a record
//!   of a collection the entry declares (`<Collection>`), a bare collection
//!   its `self` record, and a row of `bx:for="$collection:<name>"` its own
//!   record, which an event script deletes with `target.delete_record()` as
//!   `target.create_record(collection, value)` creates one; a record that
//!   fails to read is marked and kept, `target.reset_record()` and
//!   `target.export_record()` its recovery (`RecordFailure`), a subtree
//!   spreading `{Draft}` editing its records in the session until
//!   `target.save_draft()` or `target.discard_draft()`, and my whole
//!   space for the package reset or synced by `target.reset_space()` and
//!   `target.sync_space()`; `target.sign_in(account)`,
//!   `target.create_account(provider)` and `target.sign_out()` are its user's
//!   account's
//! - `$res:` a reflected resource, a [`ResourceFieldRef`], the whole of it
//!   with no field
//! - `$entity:` a reflected component, a [`ReflectFieldRef`] targeting the
//!   current entity: the element in attribute position, the text node in text
//!   position
//! - `$entity:Name/Type.field` targets the entity `bx:ref="Name"` names
//!   instead, ie `$entity:slider/Slider.value`; the names `BuildRoot`,
//!   `SnippetRoot`, `PageRoot`, `Router` and `Instance` are reserved
//!   (`ReservedRef`) for well-known entities (`PageRoot` and `Router`
//!   resolved lazily each sync pass) and may not be shadowed. `Instance` is
//!   the [`Instance`] of the document the binding is written in, settled as
//!   it builds, so a document reads the components its instance carries as a
//!   page reads its own (`$entity:Instance/DocMeta.title`), in content
//!   slotted into another as anywhere else. A binding never takes a step `>`
//!   into the scene an instance shows.
//! - `$entity:Type/..`, where `Type` names no `bx:ref` of the document but a
//!   registered component, targets the nearest self-or-ancestor entity
//!   carrying it, resolved lazily each sync pass as `Router` is, ie a scene
//!   pushed under a robot reading its sensors,
//!   `<Log value=$entity:AlvikRobot/LineSensors/>`. Components joined by `/`
//!   step down from there, each to the one descendant carrying it, ie
//!   `$entity:AlvikRobot/LeftWheel/WheelState.speed` reading a wheel beside
//!   the scene; a step matching several warns and binds nothing.
//! - `$entity:Name/@fill` binds an attribute, both ways, ie
//!   `<rect stroke=$entity:bottom/@fill/>` follows the `fill` of
//!   `<rect bx:ref="bottom" fill="red"/>`, and `$entity:@fill` is the element's
//!   own. The document writes the attribute, before or after the binding, and
//!   one it never writes is refused
//! - `$prop:` the props of the document it is written in, what the [`Instance`]
//!   using that document passed (a bound prop chains reactively), in content
//!   slotted into another document as anywhere else, at a path its fields
//!   declare; a bare `$prop` reads them whole, and a bare `$record` the whole
//!   nearest record
//! - `$param:` a param of the request the process launched with, a
//!   [`ParamRef`], read one way, ie `<FeedGenerator hostname=$param:hostname/>`
//!   launched with `--hostname=feed.example.com`. An absent param writes its
//!   `=init` default, ie `$param:hostname="example.com"`, which `--help`
//!   lists, or with none leaves the field its authored or default value. A
//!   bound field holds its `=init` from spawn, so it reads right before the
//!   binding first syncs. Under a `ServerPlugin` each is
//!   declared, optional and typed as its field, on its document's root, so
//!   `--help` lists it and `RejectUnknownParams` accepts it
//! - `$user:Type.field` is what the user set of the nearest component of the
//!   type, a [`UserFieldRef`], read one way and null where they set nothing,
//!   ie `<button title=$user:Theme.scheme/>` naming the scheme they chose,
//!   whatever scheme the page's author did. A script reads and writes the
//!   same by `target.user("Theme")`
//!
//! Bindings work in attribute position (`value=$res:Theme.contrast`), text
//! position (`{$record:name}`), as a component's field, a tag's attribute
//! (`<Dial value=$record:level/>`) or a spread's
//! (`{ReactiveChildren{items:$record:entries}}`), each an attribute entity of
//! the component's synced to the field (one way from an `$entity:` source,
//! a [`ReflectSourceRef`], ie `<Show when=$entity:Instance/DateRange.end>`),
//! and as spread-tuple items
//! (`{(Slider{value:3}, $entity:Slider.value)}`), pairing a component insert with
//! a binding on the same entity. A tag read from its whole element
//! ([`FromElement`]) binds only the attributes it names, each an attribute
//! entity it reads at run time, ie `<Token value=$prop:tone/>`.
//! A form control bound so writes what is typed or ticked back to the field:
//! `<input value=$record:title/>`, `<input type="checkbox" checked=$record:done/>`.
//! An attribute html reads by its presence is left out while its field is
//! `false` or absent, ie `<button disabled=$record:done>`.
//!
//! ## HTML's words and beet's
//!
//! Beet's powers ride HTML's own vocabulary or a component, never a parallel
//! tag, and one rule tells the two apart: a bare attribute or tag means what
//! HTML means by it, and `bx:` marks beet's own meaning. A prefab is
//! `<template>`, an element carrying [`Prefab`] whose subtree is held inert
//! as the item a [`ReactiveChildren`] clones per row, or the branch a
//! [`Show`] clones while its condition holds. A slot is HTML's
//! `<slot>` and `slot="name"` (`<Slot>` is refused with the spelling to use):
//! a child's `slot` routes it into a `<slot>` in its parent's subtree, and one
//! whose parent offers no slots at all stays HTML's attribute. A script beet
//! runs is `<script bx:run>`, sandboxed and run wherever beet is, under the
//! grant a sibling spread gives it (`beet_action`'s `ScriptConfig`). A script
//! file, `<script src="..">`, is the exception, run by a browser alone with all
//! its page's access, and markup running a script in the page any other way,
//! ie an inline `<script>` or an `on*` attribute, doesn't compile. An event handler is `<script bx:event:click>`, a
//! child of the element it answers for, which the plugin owning the event
//! runs with the event target bound to `target`: no mirror is lowered onto the
//! host, the script writing the real record through the same walk a display
//! binding reads through.
//!
//! ## Directives
//!
//! A `bx:` directive is sugar for explicit BSX and nothing else, rewritten
//! between parsing and the lowering ([`BsxDirectives`]), so the scene, a save and
//! the runtime never learn it existed. The line between the two kinds of
//! shorthand is the world: a directive needs none and runs as a document
//! lowers, where a `#[template]` needs one and runs at spawn. A rewrite's
//! output is rewritten in turn, so sugar may stand on sugar. The standard
//! set:
//!
//! ```text
//! bx:ref="name"                      the entity's key
//! bx:cfg="feature:infra"             {Cfg{cfg:"feature:infra"}}
//! bx:scope="user"                    {FieldScope{path:"user"}}
//! bx:for="entries" bx:key="name"     {ReactiveChildren{key:"name", items:$record:entries}}
//!                                    with the children wrapped in a <template>,
//!                                    a value starting `$` the binding itself
//!                                    (bx:for="$prop" iterates a list root)
//! bx:for="$collection:org.beet.beetmania.todo"
//!                                    {RecordRows{collection:"org.beet.beetmania.todo"}},
//!                                    each row its own record of the collection
//! bx:for="$folder:design/logo"       {RecordRows{folder:"design/logo"}},
//!                                    each row a document of the folder
//! <p bx:if="name">..</p>             <Show when=$record:name><template><p>..</p></template></Show>,
//!                                    a value starting `$` the binding itself,
//!                                    a fallback the `<Show>` written out with a
//!                                    <template slot="fallback">
//! bx:token:display=Flex              {InlineTokens{display:Flex}}, every
//!                                    `bx:token:<name>` on the element in one
//! <script bx:run>                    <script {RunScript}>
//! <script bx:event:click>            <script {OnEvent{event:"click"}}>
//! bx:event:click="src"               a child <script bx:event:click>src</script>,
//!                                    one `bx:event:<event>` directive for every event
//! ```
//!
//! A downstream directive is a [`BsxDirective`] installed like any registry
//! entry, `app.install(ExampleDirective)`, landing in the set [`DocParsers`]
//! carries and shadowing an earlier one for the keys it matches. A `bx:` key
//! nothing matches refuses the document.
//!
//! ```
//! use beet_core::prelude::*;
//! use beet_scene::prelude::*;
//!
//! let mut world = (ScenePlugin, RecordPlugin).into_world();
//! let section = BsxParser::spawn(
//!     &mut world,
//!     r#"<section bx:scope="user"><p>{$record:name="Ada"}</p><button bx:event:click="target.with_field('clicks', clicks => clicks + 1)">+</button></section>"#,
//! )
//! .unwrap();
//! world.update_local();
//!
//! // the `bx:scope` directive is a `FieldScope`, so the text binding
//! // resolves `user.name`, initialized from the binding's `=init`
//! assert!(world.entity(section).contains::<FieldScope>());
//! let paragraph = world.entity(section).get::<Children>().unwrap()[0];
//! let text = world.entity(paragraph).get::<Children>().unwrap()[0];
//! assert!(world.entity(text).contains::<FieldRef>());
//! assert_eq!(world.entity(text).get::<Value>().unwrap(), &Value::Str("Ada".into()));
//! // the event host carries no mirror: the script writes the document directly
//! let button = world.entity(section).get::<Children>().unwrap()[1];
//! assert!(!world.entity(button).contains::<FieldRef>());
//! ```
//!
//! ## Templates and documents
//!
//! An uppercase tag resolves by name against the type registry: a component, a
//! `#[template]`, or a `#[reflect(Resource)]` type (`<RuntimeConfig title=".."/>`
//! patches the live resource's named fields, producing no markup). Another
//! *document* is never a tag: it is an [`Instance`], naming it by a [`DocPath`],
//! relative to the document it is written in when it starts with `./` or `../`
//! and to the package (the folder the entry is in) otherwise, the extension
//! optional where one file matches and written by convention.
//!
//! ```text
//! <!-- widgets/Card.bsx -->
//! <StringField name="title" default="Untitled" description="The heading"/>
//! <U32Field name="count" min=1 max=12 default=3/>
//! <section><h2>{$prop:title}</h2><slot/></section>
//!
//! <!-- a page -->
//! <Instance document="widgets/Card.bsx" props={title:"Intro"}><p>hi</p></Instance>
//! ```
//!
//! The document is read once and held as data, and each instance builds it under the
//! instance with entities of its own, the instance's children filling its
//! `<slot>`s. A document's schema is its field components, each an entity that
//! renders nothing and whose tag is its kind ([`StringField`], [`U32Field`],
//! [`GroupField`], [`ListField`], [`EnumField`], [`DocumentField`],
//! [`SchemaField`], ..), hoisted into one [`DocumentSchema`]: named top-level
//! fields a struct in declaration order, or one unnamed field the root of any
//! kind. A field sits under the root, a group, a collection or a
//! [`EnumVariant`], never in markup, and a name is snake case. Every field
//! holds a value, its `default` or else its kind's zero, so an instance passes what
//! it means to change, and `required` alone makes an instance pass the field.
//!
//! `props` is one value of any shape, an object, a scalar, a list or one whole
//! binding (`props=$record:tags`), completed from the defaults (an omitted root
//! its own, every absent field its own) and checked against the target's
//! schema at compile, and again as it activates, where an instance the schema refuses
//! renders the refusal in its place. A document declaring no field takes no
//! props. The body reads `$prop:title`, or the whole input with a bare `$prop`,
//! and a path the schema does not declare refuses the compile; a row of a list
//! reads its item, so a list root's rows are `bx:for="$prop"` reading `$prop`.
//! A document instantiating itself, however indirectly, is refused; recursion
//! over data is a list's. Activation is the `instance` module's.
//!
//! Another package's document is named through the prefix its [`Dependency`]
//! binds, and only by a name that package exports ([`Export`]), so a file
//! moved behind an unchanged name breaks no instance: `widgets/Card.bsx`, the
//! entry declaring `<Dependency package="@beetmania.beet.org/widgets@0.1"/>`, or
//! unprefixed through a prelude (`<Import name="." from="widgets"/>`). Its
//! scene binds its own references within its package, while the slot children
//! an instance gives it bind within the package that wrote them.
//!
//! A template's root element is the tag's own entity, so an attribute beyond its
//! declared props falls through to that element: `<Link href="/docs" hidden>`
//! renders `<a href="/docs" hidden class="btn ..">`. A `class` joins the
//! element's own, any other key replaces its value, and a template with no
//! single root element refuses the attribute rather than dropping it.
//!
//! A component tag's attributes are its fields, and one naming no field is
//! refused, unless the component is an element registering
//! `#[reflect(ElementAttributes)]`, its `class` and `id` then the element's
//! own, so `<PolygonShape class="logo-part">` is selected as
//! `<div class="logo-part">` is.
//!
//! A component may hold its children unbuilt, as content it builds when it
//! chooses, by implementing [`HoldChildren`]: each child lowers into the field
//! its `slot` names, a scene body within the body.
//!
//! The remaining surface (bare-position component spreads `{(A, B)}`, the `$ref`
//! entity references, enum/struct/list literals) lives in the value grammar
//! (`beet_core`'s) and its reflection (`literal`).
//!
//!
//! # Authoring
//!
//! Every entity is authored under the tag of the type it most *is*, its head
//! ("The head" above). `<div>` and `<span>` mean "this paints as a box of
//! text" and are never a carrier for the real type: a behavior loop is
//! `<Repeat>`, a thread is `<Thread>`, a route is `<Route>`, and whatever is
//! left over rides a `{spread}` on that same entity. Bad:
//! `<div {(Route{path:"deploy"}, ExchangeSequence)}>`; good:
//! `<Route path="deploy" {ExchangeSequence}>`. Between two uppercase
//! candidates the choice is judgment, read from what the entity is: often
//! its action (`<Repeat {RunThread}>`, not `<RunThread {Repeat}>`), often the
//! noun it names (`<Thread {(Sequence, FsStore{path:".."})}>`, the route
//! above).
//!
//! A generic type resolves by base name to its sole registered instantiation,
//! as a tag exactly as in a spread, so `<Repeat>`, `<Sequence>` and
//! `<RepeatTimes total_times=2>` all author directly. Where several are
//! registered a spread names one by its arguments, its short type path:
//! `<Sequence {RunOn<Shaken>}>`.
//!
//! `<Tag/>` resolves a component or template by short type path, keys it in the
//! body by its def id ([`DefIds`]), and spawns its own entity; `{Spread}` /
//! `{(A, B)}` adds components to the *current* entity.
//! String attributes coerce to the field type (`SmolStr`, `Duration` from
//! `"30s"`, `Option<T>`, enum unit variants), so a reflect component is usually
//! authorable without a template. A `<Tag>`'s children land as its direct
//! children (slots are transparent), so a child-reading handler like
//! `{ExchangeSequence}` reads them:
//! `<Route path="deploy" {ExchangeSequence}><ExampleBlock/><ExampleAction/></Route>`.
//!
//! Two declarations act before an entry activates, each hoisted by the
//! compiler as scene meta: a `<RequireCfg>` joins its load set's requirement,
//! refused before any of the set is fetched, and a `<Secrets>` with no
//! `bx:cfg` its package record's secrets, loaded into the environment first.
//! A root admitting no such child has them beside it:
//!
//! ```text
//! <RequireCfg cfg="feature:extra"/>
//! <Sequence {CallOnReady}><Greet{name:"world"}/></Sequence>
//! ```
//!
//! A sequence route that skipped every child fails naming its unregistered
//! tags, and `beet check` elevates [`Unregistered`] to an error. `bx:cfg` atoms are `namespace:argument`
//! resolved through the `BsxConditions` seam (`feature:`, `version:`, `env:` in
//! core, downstream registers its own) with Rust's `#[cfg]` operators and
//! precedence, and an unknown namespace is a hard error, never a silent false.

#[cfg(doc)]
use crate::prelude::*;
#[cfg(doc)]
use beet_core::prelude::*;

mod bsx_parser;
mod directive;
mod lower;

pub use bsx_parser::*;
pub use directive::*;
pub use lower::*;
