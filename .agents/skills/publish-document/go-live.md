# Going live: beet.org's root and pete.beet.org

The one-time runs that move beet.org's publication to its root, announce its folders and talks, and start pete.beet.org's publication and its experience thread. Each step is a dry run read line by line, then its live run, both from a runner's clone detached at `main`, in the sitting that syncs prod's first release from main, the cutover. Log every uri in [log.md](log.md). The verbs are the [skill's](SKILL.md); check each against it and `site/main.bsx` before running.

## Before

1. Prod serves from the Worker (`https://beet.org/_tables` answers `401`), and the release about to sync serves `/presentations` and `/@pete/experience`: every announcement links a page, so none posts before its page resolves.
2. `just site-shared push` has published `site/assets`, so the release serves the social cards and the archived meetup page (`/assets/extra/sydney-meetup-2017.html`).
3. The posts' text, each page's `description`, is as the operator signed it off on 2026-12-21: a page edited since then is shown to the operator before its post.

## 1. The adoption, with the release

In the sitting that syncs the release, [the adoption](SKILL.md#adopting-a-moved-publication) first, then the sync and the probe. It posts nothing.

## 2. beet.org's announcements

The root and the blog dated 2017-03-23 and 2025-07-11, the presentations a thread of five talks, oldest first:

```sh
talks="--announce=presentations/cosmic-simulation --announce=presentations/better-game-dev --announce=presentations/intermediate-representations-for-reactive-structures --announce=presentations/unifying-the-fuller-stack-with-ecs --announce=presentations/tool-engines"
just site-social publish --announce=/ --announce=blog --announce=presentations $talks --dry-run
```

Expect 8 `would create` posts and no document: `/` and `presentations` at 2017-03-23 midnight and a second after, Cosmic Simulation two seconds after, replying to `presentations` as each talk does, `blog` at 2025-07-11 midnight. No repost, every post a backfill. `would update derived/standard-site.json`, the index remembering the folders' posts. Stop on anything else, then run it live.

## 3. pete.beet.org's publication

Its publication created at `https://beet.org/@pete`, a document for each of the 16 experiences, and the experience a thread under `@pete`'s post, oldest first:

```sh
exp=$(for f in site/routes/@pete/experience/[0-9]*.md; do sed -n 's/^slug = "\(.*\)"/\1/p' "$f"; done)
only=$(for s in $exp; do printf -- '--only=@pete/experience/%s ' "$s"; done)
announce=$(for s in $exp; do printf -- '--announce=@pete/experience/%s ' "$s"; done)
just site-social publish $only --announce=@pete --announce=@pete/experience $announce --dry-run
```

Expect `would create` for the publication, 16 documents, then 18 posts, `@pete` and `@pete/experience` at 2003 midnight and a second after, each experience at the start of its date range, those sharing a year a second apart, every experience replying to `@pete/experience`; each document `would update` again as it takes up its post. No repost by either account. Stop on a `would update` or `would delete` of any beet.org record, then run it live.

## After

`just site-social probe --stage=prod` passes: every document served, every announcement in its account's author feed. A missing one names its `--reannounce`.
