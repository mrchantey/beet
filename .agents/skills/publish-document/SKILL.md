---
name: publish-document
description: Publish a document the operator names, ie a blog post or a news item, to the standard.site publication its folder belongs to, and announce it, or a folder, on Bluesky. Covers the dry run, the live write, the sync, the probe and the run's log. Not for releasing crates (the `release` skill).
---

# Publish a document

Publish what the operator names, when told to, and nothing else. A site's publications are declared by its folder indexes' frontmatter (`[StandardSitePub]`), the nearest declaring folder claiming each listed dated page, so beet.org's is its root index's (`site/routes/index.mdx`, at `https://beet.org`) and a page is named by its route path, ie `blog/action-time` or `news/<slug>`. A folder is announced too, named by its index's route path ([below](#announcing-a-folder)). `site/main.bsx`, "The publication", is the reference for the verbs and what each writes; check every command below against it and the `justfile` before running it.

The blog's backfill, `blog/action-time` (post 4) to `blog/person-centered-tech` (post 18), is published manually one post every Tuesday, oldest first; remove this note once the last is published.

## Before the first run on a machine

The runs write through the OAuth sessions of `beet.org` and `pete.beet.org` in this machine's per-user store (`~/.local/share/beet/secrets`). A machine never signed in first runs `just beet-site atproto/login beet.org` and `just beet-site atproto/login pete.beet.org`; a real run otherwise refuses before any write. Run from a clone detached at `main` (a runner's, never the operator's own checkout).

## Publishing a document

```sh
just site-social publish --only=<route> --announce=<route> --dry-run   # read every line first
just site-social publish --only=<route> --announce=<route>
just beet-sync --stage=prod      # only once prod is cut over, see below
just site-social probe --stage=prod
```

1. Read every dry-run line before the write. Expect one new document, one announcement, one repost and an index update, no repost where the page is a backfill, dated more than 23 hours before the run. Already published documents and their announcements stay `unchanged`, except where their page changed since the last run: an edited page reads `would update` for its document, its announcement (`app.bsky.feed.post`) and the document again as it takes up the post's new cid. The announcement text is the description alone, at most 300 graphemes. A dry run after a type change reads `would update` for the lexicons it touched, and one after the package's space compiles fresh reads `would update` for every document, its `links` cid moving; both are expected. Stop on anything else.
2. Never pass `--all`. Prune a deleted or drafted page only after a dry run naming the exact record. Every run converges every announcement on its page, so an edit to a published page's description, title, `created` or slug edits its live post in place; make such an edit on purpose, with a bare `publish` dry run, then a bare `publish`. Rename a published page only behind a `<Redirect>` from its old route, or `beet check` refuses the dead url. A first announcement whose `created` is 23 to 48 hours old refuses as an accidental archive, naming the UTC day to write; fix `created` rather than passing `--allow-recent-archive`, unless an archived post is meant.
3. Write once, then sync promptly where the sync is due (below). Verify the live post and its repost. Where the sync ran, also verify in its log the Worker's upload naming the new release and the box's roll onto it, then a passing probe, the page's card with author and `created` date, and its comments reply link. On a partial failure, check what landed before resuming.
4. Log the run in [log.md](log.md): its date, publication, route and every uri written. Leave `site/derived/standard-site.json` unstaged for the operator to commit.

## Announcing a folder

Every listed folder index inside a publication is announced once named, its text and date the index's `description` and `created`, with no document. Name it by its route path, `--announce=presentations`, the root's `--announce=/`. In a folder whose index declares `[FolderMeta] threaded_announce = true` (beet.org's presentations), each item's announcement replies to the folder's, so the first time name both in one run, the folder going first whatever the order:

```sh
just site-social publish --only=presentations/<slug> --announce=presentations --announce=presentations/<slug> --dry-run
```

A first item announcement refuses while its folder's is neither posted nor named. A document no `<RoutesFolder/>` serves is named by its package path, `--announce=routes/<folder>/<file>.md`, and announces its `link_url`, `video_url` or `image_url`, the first it declares, with no document. In the dry run expect one `would create` post per new announcement, no document for a folder or a page-less document, and `would update derived/standard-site.json` once a folder is announced, the index remembering each folder's post. Log each uri as for a document. Posts dated the same day read a second apart in the dry run's `createdAt`s, each folder ahead of its items, so the AppView lists each; the milliseconds are each post's own, so they differ between the dry run and the run.

Bluesky's AppView never shows an edit, so a post it collapsed or dated wrongly shows anew only when `--reannounce=<name>` deletes it and posts it afresh, its posted replies with it, losing its replies, reposts and likes: dry run first, expecting `would remove` and `would create` for the post and each reply. After the sync, the probe names any announcement missing from its account's author feed and the `--reannounce` for it.

beet.org's root, its folders and talks, and pete.beet.org's publication go live once, by [go-live.md](go-live.md).

A publish that refuses naming `--adopt` means a publication moved to a folder above its own (ie the blog's into the site's) and has not been adopted yet; run [the adoption](#adopting-a-moved-publication) first.

## Is prod cut over?

Main declares the Worker and box split, so a `beet-sync --stage=prod` from main against a prod still serving from the box is the cutover itself: it replaces the box, moves `beet.org` to the Worker and switches the analytics database, unrehearsed and with no migration. Prod is cut over once `curl -s -o /dev/null -w '%{http_code}\n' https://beet.org/_tables` answers `401` (the Worker's signed mount refusing an unsigned request); the box's older release answers `404`. Until then:

- Run the publish and the probe, and **skip the sync**. The records, the announcement and the repost live in the PDS and need no deploy. The served index (`site/derived/standard-site.json`) waits for the next release, so the page's `<link>` tag, a pasted url's card and the comments island catch up at the cutover, and the probe fails for the new document alone. Every earlier document passing is the probe's pass until then.
- If a sync refuses naming `--elevated`, do not pass the refusal on as something to run elevated: it is the cutover's credential change, which only the `workers-deploy` plan runs.

Once cut over, the sync builds the runtimes and derived files, pushes the release, uploads the Worker with the release in its `vars` (a new version, so Workers Cache starts cold with no purge) and rolls the box's ssh runtime onto it.

## Adopting a moved publication

`--adopt=<old url>` edits the publication record found at the old url in place into the one a folder now declares: same rkey, the new url, name and description, each document keeping its rkey and announcement, its `path` rebased so its page is unchanged. beet.org's blog publication (`https://beet.org/blog`, rkey `3n34doib5mggb`) is adopted by the root once, creating the talks' documents in the same run:

1. Rehearse on beetmania first, its own accounts signed in (`just beetmania atproto/login beetmania.beet.org`, `just beetmania atproto/login beetlover.beet.org`), with the same verbs (`just beetmania social publish ..`, `just beetmania sync --stage=prod`, `just beetmania social probe --stage=prod`). Its almanac is already adopted, so a further `--adopt` there refuses.
2. Dry run:
   ```sh
   talks="--only=presentations/cosmic-simulation --only=presentations/better-game-dev --only=presentations/intermediate-representations-for-reactive-structures --only=presentations/unifying-the-fuller-stack-with-ecs --only=presentations/tool-engines"
   just site-social publish --adopt=https://beet.org/blog $talks --dry-run
   ```
   Expect `adopting the publication at https://beet.org/blog as https://beet.org`, `would update` for the publication `3n34doib5mggb` and the three published documents (`3n34dokl57dgb`, `3n455oemxkhba`, `3n4pcfh42p6pk`), five `would create` documents (the talks, no announcement), `would update` for the three announcements (`3n3ktcgprjt6l`, `3n45fja6r3u2h`, `3n4pcfp56bipk`), dated their pages' `created` rather than the day they were posted (`blog/full-stack-bevy` one second past midnight, after the blog's index sharing its day), each followed by its document again, the three reposts `unchanged`, `would update derived/standard-site.json`, and `would update` for any lexicon a type change touched since the last run. Stop on any `would delete`, a sixth created document or a created post.
3. Run it without `--dry-run` in the same sitting as the release that first serves the root's folders, right before its sync, then probe as above. Announce the folders and talks only after that sync, once the pages they link resolve. Prod served no well-known record for `/blog` before the cutover, so the adoption leaves nothing live behind; the root's well-known record and each page's `<link>` arrive with the next release.
4. Log it in [log.md](log.md). A second `--adopt` refuses, the root already holding the publication.

## Changing the pipeline

Rehearse any change reaching a publication, a document, an announcement or a lexicon on `examples/beetmania` (`https://beetmania.beet.org`) with its own accounts and secrets, dry run first, before it touches beet.org. The example stays deployed with its records for exactly this.
