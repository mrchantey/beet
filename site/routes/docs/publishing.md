+++
title = "Publishing"
description = "How a beet site publishes its pages to standard.site and announces them and its folders on Bluesky, and keeps both in step with what each page says."

[RouteMeta]
visibility = "unlisted"
+++

# Publishing

A beet site publishes its writing to the Atmosphere twice over: each dated page becomes a [standard.site](https://standard.site) document in the author's public repo, and each is announced by a Bluesky post whose replies are the page's comments. Its folders are announced too, each by its index. The site's markup is the source of truth for both. A publish run reads what the pages say and converges the records on it, so editing a page and publishing again is all an edit takes.

## Publications are folders

A folder whose index declares `[StandardSitePub]` in its frontmatter is a publication, named and described by that index's `title` and `description`:

```toml
+++
title = "Beet"
description = "A person-centered OS for homegrown tech"

[StandardSitePub]
account = "beet.org"
+++
```

Every listed dated page beneath it belongs to it, unless a nearer folder declares a publication of its own. A page is named by its route path. With the publish steps mounted at `social/publish`, as beet.org's `site/main.bsx` mounts them, publishing one is:

```sh
beet social publish --only=blog/action-time --announce=blog/action-time --dry-run
beet social publish --only=blog/action-time --announce=blog/action-time
```

The dry run is the real run against a dry copy of each repo, so every line it prints is the line the run will print. A document is only ever created for a page `--only` names, and an announcement only for what `--announce` names, so a back catalog goes out when you say and not all at once.

## What is announced

A publication announces three kinds of thing, each its own post:

- **A folder.** Every listed folder index inside a publication, the declaring one included, is announced, its text the index's `description` and its date the index's `created`, both of which `beet check` requires of it. A folder has no standard site document, so its card refs the publication alone. It is named by its route path, `--announce=presentations`, the root's by `--announce=/`. A folder's index is never an article, whatever its `created`: it gets no article header, no feed entry and no document.
- **A dated page.** Every listed dated page is a document, and its announcement refs it.
- **A dated document with no page.** A document no `<RoutesFolder/>` serves is announced all the same, its card embedding its `link_url`, `video_url` or `image_url`, the first it declares, and it gets no document. Having no route, it is named by its package path, `--announce=routes/@pete/experience/9-nao.md`.

An undated document is never announced.

## Threads

A folder whose index declares `threaded_announce` posts its items' announcements as replies to its own:

```toml
[FolderMeta]
threaded_announce = true
```

The folder's announcement goes out first in any run that names both, and an item's first announcement is refused while its folder's is neither posted nor named.

A thread syndicates less than a top-level post: a reply reaches its thread's readers, while a top-level post reaches every follower's timeline. Neither is better, it is a tool either way. A catalog, ie a back catalog of talks or a career's experience, can be backfilled quietly as a thread, while news, ie a blog, stays loud as top-level posts.

## Announcements converge

An announcement is what its page says. Its text is the page's description, its links, mentions and hashtags made live; its `createdAt` is the page's `created`, or when it was posted where [its folder says so](#what-dates-an-announcement); its link card carries the page's url, title, description and social card. Every run compares each announcement with what its page now implies and rewrites any that differ in place, `createdAt` and its thread included, since the author is in charge of what a page says. Naming it is only needed for its first announcement.

Bluesky's AppView ignores an edited post, so the app goes on showing the post as first indexed: the repo is accurate, the app is not. `--reannounce=<name>` deletes an announcement and posts it afresh at what its page now implies, its thread's replies with it, for a change the app must show. Its replies, reposts and likes go with the old post.

## What dates an announcement

An AppView places a post in a feed by its date, so the date decides whether an old page goes out as history or as news. A folder's index says which for each item in it:

```toml
[FolderMeta]
announce_date = "posted"
```

- **`created`**, the default, dates an announcement when its page was written. A back catalog, ie talks or a career, fills in an account's past: an old item reaches no follower's timeline, is labeled archived, and is never reposted.
- **`posted`** dates it when it went out, however old the page. A blog's posts are news the day they are announced, so they reach followers and are reposted. The page keeps its own `created`, and so does its document.

The date a post went out is read from its record key, which is minted as it is posted, so nothing else stores it and every later run dates it the same. A folder that starts to declare `posted` has its earlier announcements corrected in the repo by the next run, and `--reannounce` posts afresh one the app shows at its old date. The folder's own announcement is an item of the folder above, and is dated as that one declares.

## Dates on the same day

An AppView lists one post an author dates a given instant in their profile feed, and keeps the instant even once that post is deleted, so posts sharing a `created` day would collapse into one entry. An account's announcements dated the same day are therefore a second apart, in the order they are announced: each folder index ahead of its items, the items in their folder's order, so a thread reads top to bottom. The second comes from the content alone, so a second run dates each the same, while the millisecond is the post's own: a new post takes one that is never 0, as a day's start is, nor that of the post it replaces, and a post in its second stands as written. A `created` written with a time is dated to its second. `beet social probe` checks every announcement is listed in its account's author feed, naming the `--reannounce` for one that is not.

## Identity follows redirects

An announcement is identified by the url its card embeds, followed through the site's `<Redirect>`s. Renaming a file or a slug behind a redirect therefore edits the existing document and announcement rather than publishing a second:

```html
<Redirect path="blog/full-stack" redirect="/blog/full-stack-bevy"/>
```

A url once published never dies. The site's derived index (`derived/standard-site.json`) remembers every route each document was published at, and `beet check` reports any of them that neither routes nor redirects, since a reader, or an announcement's card as the AppView first indexed it, may still hold it.

A publication that moves to a folder above its own, ie a blog folded into its site's, is adopted in place with `--adopt=<its old url>`: the record keeps its rkey and takes its new url, name and description, and each document keeps its announcement.

## The archived badge

Bluesky's app labels a post archived when its `createdAt` is more than a day before the AppView indexed it ([social-app, `PostThreadItem.tsx`](https://github.com/bluesky-social/social-app/blob/6471e809aa28f0319bde4aa1f362679e3723d298/src/view/com/post-thread/PostThreadItem.tsx#L779-L781)). An announcement dated its page's `created` about a page written last year is honestly labeled archived, which suits a back catalog. One dated as `posted` never is.

The accident to avoid is the current post whose `created` is a stale UTC day, ie yesterday's date written in a timezone ahead of UTC. A first announcement dated more than 23 hours and less than 48 hours ago is refused, the message naming the UTC day to write instead. Pass `--allow-recent-archive` to mean it. Anything older is taken as an intended archive, and an edit is never refused, the AppView ignoring it.

## Reference

- `site/main.bsx`, "The publication", lists the verbs and what each writes.
- `FolderMeta` declares `threaded_announce` and `announce_date`, beside `DocMeta` and `RouteMeta` in the [router crate](/docs/crates/beet_router)'s metadata.
- An account with `auto_repost` reposts every announcement crediting it as an author, except those of a publication nested in one it publishes, so a folder published from its own account is never syndicated by the site around it. A backfill, an announcement dated more than 23 hours before the run, is never reposted, since a repost is dated when made and would surface it in followers' timelines as news; a repost it already has stays.
- The [router crate](/docs/crates/beet_router) declares `<StandardSite/>` and the publish steps.
