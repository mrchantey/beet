---
name: beet-rendering
description: Iterate on the beet rendering pipeline, which renders target-agnostic scenes to the web (HTML + CSS) and the terminal (charcell ANSI). Covers the change-render-verify loop, instrumentation to root cause, and reading generated CSS. Use when changing pages, widgets or style rules.
---

# Iterating on Beet Rendering

Pages are authored once as target-agnostic scenes and rendered to three sinks: the web (HTML + CSS, and in the browser the live DOM the same world patches in place) and the terminal (charcell ANSI). This skill is how to change them and get it right. System reference: `rendering-system.md`. Charcell internals + true terminal width: `charcell.md`. Screenshots: `webdriver.md`. No-code (markup) sites + matching a compiled reference for parity: `no-code-sites.md`. Live reference (previous, web-only site): `.agents/references/beet_old`. Bare paths in these pages are relative to the root of the checkout holding this skill; the `.md` pages sit beside this file.

## Attitude

The live reference is the bar. "Not broken" is not the bar. Find the gap between it and the new target, then close it.

- **Make the call.** Nothing is "deferred" or "needs design". Pick the right behavior and implement it. If the framework can't express it (a missing CSS combinator, a missing property), add that capability rather than working around it in the widget.
- **Fix the cause, not the symptom.** Misaligned carets, runaway indents, a rail that resizes per page are usually *one* upstream cause in the cascade. Patching the widget hides it and it comes back. Instrument until you can see *why* a node sits where it does, then fix that one thing. (The sidebar's whole list of visible bugs reduced to two cascade bugs: a media-blind rule merge and properties wrongly marked inherited.)
- **Both targets, every change.** They share the rule set but use different layout engines; a fix on one can break the other.
- **It's trivial to look.** One command renders the terminal, one screenshots the web. No excuse for shipping something that looks wrong — watch for empty lines, runaway indents, misaligned carets.

## The loop

There is no compiled site to run: `site/` is the reference, a no-code entry the `beet` CLI serves, and one served process answers both targets, the request's `Accept` header choosing the renderer. Run everything from the checkout root.

1. Change the page, widget, or rule.
2. **Serve:** `cargo run -p beet-cli -- --entry=site serve --server=http` (:8337, `--port=` for another, `--watch` to pick up a save; stop it with `pkill -x beet`).
3. **Terminal:** one shot, no server: `cargo run -p beet-cli -- render site --route=/<path> --accept=text/vnd.beet.charcell --cols=80` prints the plain glyphs with no escapes to strip, at exactly the width `--cols` names (`--accept=text/ansi-term` keeps the color; `--island-fallbacks` renders each island's fallback offline; no `--route` sweeps every public page into `--out`). Over the served site, `curl -s -H 'Accept: text/ansi-term' localhost:8337/<path>?cols=120`, read through the stripper in `charcell.md`. This is the **unbounded** render (auto-grows to content height), so anything keyed on the terminal *height* (viewport-fill `min-height: 100vh`, footer-at-bottom) does **not** show here. Verify those in the **live TUI** (fixed-size `Buffer`): `beet --entry=site serve --server=tui`, or in a test the `SiteHost` harness in `tests/beetmania_tui.rs`, which renders at a set viewport and exposes `frame()`.
4. **Web:** the same server, `cargo run -p beet-cli -- screenshot http://localhost:8337/<path> --output=out.png` (`webdriver.md`).
5. **Lint:** `cargo run -p beet-cli -- check site` after any change under `site/`.
6. **Tests:** `cargo test -p beet_ui --lib` (`--snap` to update snapshots); the served site in a real browser is `tests/site_browser.rs`, its header carrying the command.

## Instrument to root cause

A throwaway harness beats re-rendering the whole site. Build the *real* widget in a world with the *real* rule set and dump per-node facts:

- **Charcell:** spawn the scene in a `(scene plugins, CharcellPlugin, MaterialStylePlugin)` world, attach a `FlexBuffer`, run the `PostParseTree` schedule, then query every entity's `Element`/`LayoutRect`/`LayoutStyle`/`BoxStyle` and print tag, display, `x..max`, resolved padding. One run shows whether a node is misplaced by its own box or by an inherited/leaked value.
- **Web:** in `page.evaluate`, `getComputedStyle` + `getBoundingClientRect` over the elements in question; dump width/display/padding/transform. A "134px rail that should be 256px" is one query from the answer (a flex sibling shrinking it).

Promote a harness that earns its keep into a regression test (see `widgets/chrome/sidebar.rs` `mod test`).

## Read the generated CSS, not just pixels

Charcell reads the style enum; CSS reads `AsCssValue`. They can disagree, a value valid for the terminal may serialize to CSS the browser silently drops. After a style change, grep the `<style>` block for the selector and confirm the declarations are real CSS, then screenshot.

## Sub-agents

Optional, for breadth (crawling the live site, porting many similar pages). They do not inherit `CLAUDE.md`; restate the conventions that matter in the prompt.

## When done

Fold what the pass taught you back into these files. Cut anything now wrong or redundant. Keep them terse.
