//! Target-agnostic styling: classes, declarations, design tokens and the
//! cascade that resolves them for every target.
//!
//! # The cascade
//!
//! Every [`Rule`](crate::prelude::Rule) ranks by its
//! [`RuleOrigin`](crate::prelude::RuleOrigin) (a user agent default, an author
//! rule, a direct look), then its selector's specificity, then its order, as
//! CSS's cascade does. The output is target agnostic: [`ComputedStyle`]'s
//! components ([`VisualStyle`], [`LayoutStyle`], [`BoxStyle`],
//! [`PositionStyle`], ..) say nothing about where they are drawn, and each
//! target maps them onto its own, the terminal onto cells, a document writer
//! onto a file's formatting, a window onto its nodes.
//!
//! A target declares what it is with a [`Medium`](crate::prelude::Medium)
//! beside its [`MediaViewport`](crate::prelude::MediaViewport) on the surface
//! entity, and every `@media` rule matches against the nearest surface an
//! element renders under ([`MediaQuery::matches`](crate::prelude::MediaQuery::matches)):
//! the charcell buffers are [`Terminal`](crate::prelude::Medium::Terminal),
//! as is a tree under no surface. A live surface's tree is resolved into its
//! components by the `resolve_styles` system; a writer resolves a tree for a
//! file through the pure [`CascadeQuery`], stating its medium, viewport and
//! color scheme in a [`MediaContext`](crate::prelude::MediaContext) and
//! writing nothing, so the same tree may be on screen as it writes. The web
//! needs neither: the browser cascades the serialized stylesheet itself.
//!
//! # Scope
//!
//! A [`RuleSet`](crate::prelude::RuleSet) and a [`Theme`](material::Theme)
//! are components resolved by ancestry from the entity that asks
//! (`AncestorQuery`), never world resources, so one world holds many trees each
//! wearing its own: a terminal session's, another package's beside the
//! host's. The global entity (`World::global`) holds the defaults every tree has unless it
//! declares another, the rules every plugin registers
//! (`world.global_mut().get_or_init::<RuleSet>()`) and the global palette, which
//! `MaterialStylePlugin` installs; a tree no theme applies to is an error,
//! never a silent default. A subtree
//! carrying a `Theme` gets a rule set of its own laid over the enclosing
//! one's, holding its tones, and a rule declared under it (a `<Rule>`, an
//! inline class) lands there, so it styles that subtree alone. The cascade
//! resolves an element through every layer of its scope and a `<Stylesheet/>`
//! bakes them flattened ([`StyleQuery`]), so a page wears the same theme on
//! both targets. A tree built apart from where it is served, a page built per
//! request, is a scope of the route it was built for (`ScopeOf`), and a
//! tree that must not see the one it is mounted under, another package's
//! hosted under a route of the host's, a scope of the global entity.
//!
//! A scope is the package's, and a surface is its user's: what a user
//! lays over every theme it is shown, a terminal session's own keys and its
//! account's home record, is the surface's [`UserTheme`](material::UserTheme),
//! never the scope's. Each scope's tones laid under that user land in the
//! surface's [`UserDefaults`](crate::prelude::UserDefaults), which the
//! cascade reads before the scope's own `:root` defaults for every element
//! rendering on that surface, so two sessions showing one page each wear
//! their own colors. Every reader of a user's colors (the cascade, a
//! picture drawn of the tones, a raster) reads them through one
//! [`UserTonesQuery`](material::UserTonesQuery), and what leaves the page
//! (a derived file, an icon, a card) reads its scope's tones alone.
//!
//! On the web a user's theme is the scene's: a patch of the package's
//! `Theme` in their space, or their home's theme record, laid over the scene
//! by whichever runtime renders the page, the origin's service worker for a
//! returning user and the tab's own once booted, so the page's sheet bakes
//! their tones and the browser paints them first. The scene editor's
//! inspector aimed at the theme (`<ComponentInspector component="Theme"/>`)
//! writes either, and the scheme toggle (`<ColorSchemeToggle/>`) its
//! `scheme`. A tone only a drawing names, an inline svg's fill, is declared
//! by the page's sheet beside the tones its rules read
//! ([`StyleQuery::markup_variables`]), so the drawing follows the user too.
//!
//! A rule may also be gated on a color scheme ([`Rule::scheme`](crate::prelude::Rule),
//! `<Rule scheme="dark">`): it applies where the element's nearest
//! `.light-scheme`/`.dark-scheme` class names that scheme, the page's own on
//! both targets, so whatever looks different per scheme (an image, a border)
//! is one rule rather than a script, and the web serializes it as an
//! `@scope (.dark-scheme) to (.light-scheme)` block.
//!
//! A web page whose root wears neither class follows the system, live and
//! with no script: the sheet holds every rule of a scheme, one it gates and
//! one of its class alone, a second time under
//! `@media (prefers-color-scheme: ..)` for a root of no class
//! ([`CssRule::preferred`](crate::prelude::CssRule::preferred)).
//!
//! # An element's own declarations
//!
//! An [`InlineTokens`](crate::prelude::InlineTokens) holds an element's own
//! parsed declarations, as an html `style` attribute does: the cascade reads
//! it above every rule of every origin with no selector to match, so
//! changing it re-resolves that element and what inherits from it alone.
//! `bx:token:fill=$token:Primary` writes one, the ooxml reader's direct
//! formatting lands in one, and a typed inline token ([`Fill`], [`Stroke`],
//! [`Opacity`]) is a component whose set fields are declarations in it, what
//! an inspector edits and a tween addresses ([`TypedInlineTokens`]).
//!
//! Each target writes it its own way. The web keeps css classes: a page's
//! sheet mints one class per distinct [`InlineTokens`] among the elements it
//! renders, in the `Direct` origin, which the html writer and the DOM both
//! add, so identical declarations share one and no `style` attribute is
//! written, while the live DOM sets a changed one's CSSOM properties rather
//! than minting a class per frame. The terminal resolves it with every rule,
//! and a raster, which reads no css, gets each svg element's looks written
//! in ([`SvgRasterMarkup`](crate::prelude::SvgRasterMarkup)).
//!
//! # Design tokens
//!
//! A `$token:Name` binding, in a `<Rule>`, a `bx:token`, an
//! [`InlineTokens`](crate::prelude::InlineTokens) or a [`Paint`], names a
//! design token ([`DesignTokens::bind`](material::DesignTokens::bind)): one
//! Rust names, a Material role or ref, `$token:Primary`, or any tone of a
//! palette, `$token:Primary24`, else one a document declares in scope.
//!
//! A document declares a token's value as a `<Rule>` declares a property's,
//! with [`DeclaredToken`](crate::prelude::DeclaredToken), scoped, selected and gated as
//! a `<Rule>` is:
//!
//! ```html
//! <Token name="LogoBottom" value="$token:Primary24"/>
//! <Token name="LogoBottom" value="$token:Primary45" scheme="dark"/>
//! <Token name="LogoCorner" type=Length value=Px(8.0)/>
//! <Rule class="logo-part" fill="$token:LogoBottom"/>
//! ```
//!
//! An alias is followed through the cascade, written on the web as `var(..)`
//! of the aliased token's variable, so it follows whatever changes that
//! token, a visitor's theme applied in the browser included. A literal is a
//! constant of the token's schema, its key's or the type `type` names. A
//! token derived from anything that can change outside the world is always
//! an alias, never a copy of its value. A binding no scope declares, or
//! declares holding another schema than the binding reads, is refused by
//! name.
//!
//! # Variable names
//!
//! The web sheet names each token's variable by its
//! [`FormatVariables`], which shortens or hashes it per build, so nothing
//! outside the bake may spell one. The exception is a token that is a field
//! of a typed record (`css_variable!(.., record = Type, field = "..")`), which
//! every sheet declares under the name that address gives it
//! ([`CssVariable::of_field`]), held by a test: the palette tones,
//! `--org-beet-ui-themeTones-primary-40` ([`material::tones`]). A sheet
//! declares the 95 tones of [`ThemeTones::fixed_tokens`](material::ThemeTones::fixed_tokens)
//! and every other tone something in it reads
//! ([`AsCssRule::on_demand`]), while the terminal and a raster resolve any.
//!
//! # Fonts
//!
//! A typeface token names families, a face's files are declared like any
//! rule: `<FontFace family="Inter" src=["assets/fonts/InterVariable.woff2",
//! "assets/fonts/InterVariable.ttf"] weight="100 900"/>`
//! ([`FontFace`](crate::prelude::FontFace)) lands in the
//! [`RuleSet`](crate::prelude::RuleSet) of its scope, owned by its entity and
//! going with it. Each target takes what it reads: the web's page sheet
//! writes an `@font-face` per face before every rule, a raster (the `raster`
//! feature) loads each face's TrueType or OpenType file from the scope's
//! `BlobStore` and sets text only in faces so declared (`ScopeFonts`), and
//! the terminal, whose glyphs are its own, ignores them.
//!
//! Conventions:
//! - Colocate a widget's own classes with the widget: a class only that widget
//!   emits is declared and styled beside it, never in a central rules file.
//!   The exception is the *shared* vocabulary in [`material::classes`], the
//!   names more than one widget emits and any styling system may implement; a
//!   widget reaching `classes::CARD_FILLED` is emitting a shared name, not
//!   surrendering ownership of its own styling.
//! - A widget with only one class uses `inline_class!` rather than registering
//!   a named rule. A plain declaration is a `(prop, value)` pair; to point a
//!   prop at a design token use `Declaration::token(prop, value)`, ie
//!   `Declaration::token(BackgroundColor, colors::InverseSurface)`.
//! - Put the `inline_class!` in a helper function (eg `fn toast_style() ->
//!   impl Bundle`) when it is more than two tokens long; keep it inline at the
//!   call site otherwise.
mod animate;
#[cfg(feature = "scene")]
mod bsx_style;
mod color_scheme;
mod css;
mod elements;
pub mod material;
pub mod properties;
mod resolve_styles;
mod style_plugin;
mod style_query;
#[cfg(all(feature = "syntax_highlighting", not(target_arch = "wasm32")))]
pub mod syntax;
mod typed_inline;
mod values;
pub use animate::*;
#[cfg(feature = "scene")]
pub use bsx_style::*;
pub(crate) use color_scheme::*;
pub use css::*;
pub(crate) use elements::*;
pub use resolve_styles::*;
pub use style_plugin::*;
pub use style_query::*;
pub use typed_inline::*;
pub use values::*;
