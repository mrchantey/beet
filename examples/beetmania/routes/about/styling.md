+++
title = "Styling"

[RouteMeta]
order = 3
+++

# Styling

Style is semantic classes and design tokens, never raw CSS, so a page renders the same on the web and in the terminal. There are two no-code seams for it: named rules and one-off inline styles.

## Named rules

`templates/Styles.bsx` is a list of `<Rule>` declarations, instantiated once from `main.bsx` via `<Instance document="templates/Styles.bsx"/>`. Each rule is the markup analogue of a typed Rust rule: the selector comes from `class`/`tag`/`state`, every other attribute is a declaration in BSX enum form, and a `"$token:Role"` value binds to a Material color token.

```html
<Rule class=["swatch", "primary"]
      width=Rem(8.0)
      height=Rem(3.0)
      background-color="$token:Primary"
      color="$token:OnPrimary" />
```

That rule colors these boxes beet red from the theme's `Primary` token, so they track the brand color and the active color scheme on both targets:

<div class="design-row">
	<div class="swatch primary">One</div>
	<div class="swatch primary">Two</div>
	<div class="swatch primary">Three</div>
</div>

They sit side by side because a second rule, `design-row`, lays its children out in a wrapping flex row, spaced on the web and the terminal alike.

## Inline styles

For a true one-off, put a `bx:token` directive straight on the element. It is the markup twin of an element's `InlineTokens` in Rust: the declarations are the same kebab property names and enum values, kept on that one element as its own declarations, which outrank every rule.

```html
<section bx:token:display=Flex bx:token:flex-direction=Vertical bx:token:align-items=Center bx:token:max-width=Rem(40.0)>
```

The landing page hero is exactly this: a centered column constrained to a readable measure, declared once with no stylesheet. Note the enum form is `flex-direction=Vertical` (a CSS column), matching the value type rather than the CSS keyword.

## When to use which

Reach for a `<Rule>` whenever a style is shared by more than one element, so the vocabulary lives in one place. Reach for `bx:token` for a layout that belongs to a single element and nowhere else.
