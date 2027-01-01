# beet_project

A project's work as documents: each issue a file people and agents edit, its folder its parent, and where it stands worked out from the tree. It is for any project, ie a cooking contest or the building of a runtime.

```md
+++
title = "Judge the entries"
description = "Taste each one and choose a winner."

[Issue]
assignee = "actors/ada.md"
awaits_issues = ["./entries.md"]
+++

What to look for, and who decides a tie.
```

## An issue

| Written in the file | Means |
| --- | --- |
| `draft = true` | its author is still writing it |
| `assignee` | the actor who has it, by their document, at most one |
| `awaits_issues` | the issues to be completed first |
| `awaits_review` | the actors whose yes it needs before it starts |
| `reviewed_by` | those who said yes |
| `outcome` | how it ended: `"completed"`, `"canceled"`, `"rejected"`, or `{ superseded = "./other.md" }`, the issue that took over |

The first is the document's own and the rest its `[Issue]` table (`Issue`). A path starting with `./` or `../` is relative to the file holding it and any other to the package, its extension left off where one file alone matches.

`contest/index.md` holds `contest/judging.md`. An issue moves to `contest/judging/index.md` with its first child and keeps its place in the tree, though a path naming the old file is then a mistake.

Whoever writes an issue that needs somebody's yes names them in `awaits_review`. To review it is to move their own name to `reviewed_by`, leave it there and write what to change, or end the issue as `"rejected"` with why. It may have an assignee already, who starts nothing until the list is empty.

## Its state

Nobody writes where an issue stands. It is in the first of these that fits (`IssueState`):

| State | When |
| --- | --- |
| Broken | its file has a mistake in it, or sits where it cannot |
| Done | it has an outcome |
| Draft | it, or an issue above it, is a draft |
| To review | it awaits somebody's review |
| Blocked | something it, or an issue above it, waits on is not completed, or an issue above it awaits a review or is broken |
| To verify | it has children and every one is done |
| In progress | it has children still open |
| Assigned | it has an assignee |
| Ready | none of these, so anybody able may take it |

- **Only a completed issue ends a wait.** One canceled, rejected or superseded never clears by itself, so whoever waits on it decides what that means.
- **Children being done never closes a parent**, which its assignee verifies and then ends.
- **Progress** is the share of the leaves beneath an issue that are done, the drafts counted beside it and never in it (`IssueProgress`).

## What is wrong with it

A mistake makes the issue holding it Broken and is named there (`IssueFault`), every one of a file's at once, and the rest of the tree still answers. Beside what does not read, each of these is one:

- a path naming no issue, more than one, or a place outside the package
- two files at one place, ie `judging.md` beside `judging/index.md`, and a folder with no `index.md`
- a wait nothing could meet: on itself, on an issue above or beneath it, or on one that cannot be done before it starts
- a review awaited of somebody who gave it, and an issue completed without one it asked for
- an ended issue holding an open one, and one superseded by itself

`beet check` fails on each of them, naming the file, beside what the package's compile refuses, ie an unknown field of `[Issue]` or a path naming no file. It looks beneath the highest folder above an issue that is named `issues` or has an issue for its own page, where every file is to be an issue. One with no such folder above it has no parent, which is a mistake, and a package with no issues has none to make.

## Reading a tree

An `IssueTree` is built from what each document declares (`IssueDocument`), so it needs no package, page or file. An `IssueNode` of it answers for one issue, its `state`, `progress` and `blockers`, and walks to those around it.

## A card

`IssueCards` draws an issue as a card, for a browser and a terminal alike: its title, description, state and assignee, how far along the work beneath it is, and what its state asks of somebody:

| State | The card adds |
| --- | --- |
| Broken | its file's path and every mistake in it |
| Done | how it ended, the title of one not completed struck through |
| Draft | the draft above it, where it is not one itself |
| To review | whose review it awaits |
| Blocked | each thing it waits on, its state and who has it, and whose wait it is where that is an issue above |
| To verify | who is to check it, or that nobody holds it |
| Ready | that anybody able may take it |

The url of each document and each actor's name and picture are given to it, the tree holding neither: `ProjectIssues` has the actors. Pressing a card opens its issue and a link in it that link, and nothing on it changes a file.

## A board

`<IssueBoard/>` in a layout shows the work beneath the issue whose page it is on, a card each in columns. On the page of an issue with none beneath it, it shows where that issue stands, who reviewed it, what it waits or waited on and what waits on it, and on an actor's page a card for each issue they hold or are to review. It shows nothing on any other page. It reads the package record as the page builds, so in a package served with `--watch` an edit to a document shows on the next refresh:

```bsx
<main>
	<IssueBoard/>
	<slot/>
</main>
```

`folder` names where the issues are, `issues` where unset. What a board shows is kept in its page's address (`BoardView`), each choice above the columns a link to the same page at another address, and a value it does not know, or a choice misspelled, ie `sate=ready`, shows no cards and is named.

The parts it is drawn with serve a board of anything else: a `BoardCard` for each piece of work, in `CardColumns`.
