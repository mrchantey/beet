---
name: publish-document
description: Publish a document, ie a blog post or a news item, to its standard.site publication and announce it on Bluesky, when the operator says to. Covers the dry run, the live write, the sync and the probe. Not for releasing crates (the `release` skill).
---

# Publish The Full Moon Harvest

**Current state:** `bevys-five-and-beets-alive` was published and announced on December 15, 2026, its sync waiting on prod's cutover. The next unpublished post is `action-time` on December 22. `full-stack-bevy` (December 1) and `ecs-router` (December 8) were announced earlier, and the launch execution record (`~/me/factory/beet/reports/publish.md`) confirms the first's announcement, repost, and live reply. Do not rerun any announcement.

**The publication is the site's**, from `folders` phase 8's landing on main (until then the blog's commands are `--only=<slug>`, the publication at `/blog`). The root index (`site/routes/index.mdx`) declares it in its frontmatter, `[StandardSitePub]`, at `https://beet.org`, so every listed dated page claims it and a slug is its route path, ie `blog/action-time`. Until the one-time adoption below has run, the live record is still the blog's, at `https://beet.org/blog`, and every publish refuses, naming `--adopt`.

The publish now also converges beet's lexicons (`com.atproto.lexicon.schema/org.beet.*`, resolved through `_lexicon.beet.org` and `_lexicon.space.beet.org`) and gives each document a `links` pointer to its `org.beet.scene` record. That record lives in the package store, which the deploy publishes as the account's public repo, so the pointer does not resolve through the PDS yet (atmospheric-os phase 12). A dry run after a type change reads `would update` for the affected lexicons, and one after the package's space is compiled fresh reads `would update` for every document, its `links` cid moving; both are expected.

## Once, adopting the root publication

Run this on the first Tuesday after `folders` phase 8 lands on main, before that week's post, from the same detached clone. It edits the blog's publication record in place (same rkey `3n34doib5mggb`) into the site's, its url `https://beet.org` and its name and description the root index's, and gives each published document's path its `blog/` prefix, so every document keeps its record and every announcement still points at it.

1. Rehearse on beetmania first, its accounts signed in on this machine (`just beetmania atproto/login beetmania.beet.org`, `just beetmania atproto/login beetlover.beet.org`): `just beetmania social publish --adopt=https://beetmania.beet.org/blog --dry-run`, then without `--dry-run`, then `just beetmania sync --stage=prod` and `just beetmania social probe --stage=prod`. Its dry run reads `would update` for the publication `3n2rvxjq4vvba` and the five documents, the three reposts `unchanged`.
2. The same run creates the presentations' documents, so set the five slugs once, then dry run:
   ```sh
   talks="--only=presentations/thinking-spatially --only=presentations/better-game-dev --only=presentations/intermediate-representations-for-reactive-structures --only=presentations/unifying-the-fuller-stack-with-ecs --only=presentations/tool-engines"
   just site-social publish --adopt=https://beet.org/blog $talks --dry-run
   ```
   Expect `adopting the publication at https://beet.org/blog as https://beet.org`, `would update` for the publication `3n34doib5mggb` and the three documents (`3n34dokl57dgb`, `3n455oemxkhba`, `3n4pcfh42p6pk`), five `would create` documents (the talks, no announcement), the three reposts `unchanged`, `would update derived/standard-site.json`, and `would update` for any lexicon a type change touched since the last run. Nothing reads `would delete`; stop if anything does or if a sixth document would be created.
3. `just site-social publish --adopt=https://beet.org/blog $talks`, then the sync and the probe as the week's run does (below), the sync only once prod is cut over. Prod serves no well-known record for the blog today, so the adoption leaves nothing live behind; the root's well-known record and each article's `<link>` arrive with the next release.
4. Log the run in [log.md](log.md), then publish the week's post as usual. A later `--adopt` refuses, the root already holding the publication.

## Tuesday morning, Pete’s local time

From a clone detached at `main` (a runner's, never the operator's own checkout), take the next unpublished post, oldest `created` first, its slug the queue's below prefixed with `blog/`. Publish one per week. If a Tuesday slips, shift the queue one week rather than doubling up. Append new posts in `created` order once they are ready. The runs write through the OAuth sessions for `beet.org` and `pete.beet.org` in this machine's per-user store (`~/.local/share/beet/secrets`), so a machine never signed in first runs `just beet-site atproto/login beet.org` and `just beet-site atproto/login pete.beet.org`, a real run otherwise refusing before any write.

```sh
just site-social publish --only=blog/<slug> --announce=blog/<slug> --dry-run
just site-social publish --only=blog/<slug> --announce=blog/<slug>
just beet-sync --stage=prod      # only once prod is cut over, see below
just site-social probe --stage=prod
```

**Is prod cut over?** Main declares the Worker and box split (`workers-deploy` phase 9), so a `beet-sync --stage=prod` from main against a prod that still serves from the box is the cutover itself: it replaces the box, moves `beet.org` to the Worker and switches the analytics database, unrehearsed and with no migration. Prod is cut over once the Worker answers its apex, which `curl -s -o /dev/null -w '%{http_code}\n' https://beet.org/_tables` shows as `401` (the Worker's signed mount refusing an unsigned request), where the box's older release answers `404`. Until then:

- Run the publish and the probe, and **skip the sync**. The records, the announcement and the repost are written to the PDS and need no deploy. What waits for the next release is the served index (`site/derived/standard-site.json`), so the live article's `<link>` tag, a pasted url's card and the comments island catch up when prod is next released, at the cutover. So the probe fails for the week's post alone, its page not yet linking its document in its head, and the committed index differing from the public repo. Every earlier post passing is the probe's pass until then.
- If a sync refuses naming `--elevated`, do not pass the refusal on as something to run elevated. It is the cutover's credential change, and only the `workers-deploy` plan runs it.

Once prod is cut over, the sync is one command again: it builds the runtimes and the derived files, pushes the release, uploads the Worker with the release in its `vars` (a new version, so Workers Cache starts cold with no purge) and rolls the box's ssh runtime onto it.

1. Before the write, read every dry-run line. Expect one new document, one announcement, one repost and an index update. Already published documents stay `unchanged`. The announcement text is the description alone, with at most 300 graphemes. Stop on anything unexpected. Never use `--all`. Only prune a deleted or drafted page after a dry run naming the exact record.
2. Write once, then sync promptly where the sync is due (above). Verify the live post and repost. Where the sync ran, also verify in its log the Worker's upload naming the new release and the box's roll onto it, then a passing probe, the card with author and `created` date, and the article’s comments reply link. On a partial failure, check what landed before resuming. Never edit a live announcement. For an intentional edit to an already published document, use a bare `publish` dry run followed by a bare `publish` instead.
3. Log the actual date and URIs in [log.md](log.md) and update Current state before ending the run. Leave `site/derived/standard-site.json` unstaged for Pete to commit. Rehearse any pipeline change on `beetmania.beet.org` using `just beetmania` and its own accounts and secrets before it touches prod. See `site/main.bsx`, "The publication", for the command reference.

## Tuesday queue

| Date | Slug |
| --- | --- |
| 2026-12-01 | `full-stack-bevy` (announcement only) |
| 2026-12-08 | `ecs-router` |
| 2026-12-15 | `bevys-five-and-beets-alive` |
| 2026-12-22 | `action-time` |
| 2026-12-29 | `declarative-state` |
| 2027-01-05 | `folk-technology` |
| 2027-01-12 | `malleable-application-framework` |
| 2027-01-19 | `its-all-been-done-before` |
| 2027-01-26 | `multi-interface-applications` |
| 2027-02-02 | `application-level-homoiconicity` |
| 2027-02-09 | `user-modifiable-users` |
| 2027-02-16 | `gentle-slopes-up-lonely-mountains` |
| 2027-02-23 | `engines-not-frameworks` |
| 2027-03-02 | `atproto-isnt-malleable-yet` |
| 2027-03-09 | `bevy-standardizes-malleable-software` |
| 2027-03-16 | `html-was-a-mistake` |
| 2027-03-23 | `standardizing-standard-site-content` |
| 2027-03-30 | `building-an-atmospheric-os` (draft, only if ready) |

Once the queue is empty, publish each new post the Tuesday after it is written.

## Rewrite this skill before using it

This skill is still the weekly blog runbook it was written as. Whoever next uses or changes it, folders phases 8 to 11 among them, first rewrites it whole as a general skill, then deletes this section:

- It publishes what the operator names, whenever he says so, for whichever publication the site declares: "publish this blog post", "publish this news item". Forget the weekly cadence entirely: no Tuesday, no queue, no one-per-week rule, no shifting a slipped week. Delete the Tuesday queue.
- Keep the safety rules: read every dry-run line before a write, rehearse a pipeline change on beetmania first, never edit a live announcement, never pass `--all`, the operator's OAuth sessions and their first sign-in, the cutover check while prod is not cut over, and verifying the live post afterwards.
- Keep [log.md](log.md) as the record of every run, its columns naming the publication.
- Check every command against the current `site/main.bsx` and `just` recipes rather than trusting the text above.
