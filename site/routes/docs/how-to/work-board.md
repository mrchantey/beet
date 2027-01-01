+++
title = "How to keep your work on a board"

[RouteMeta]
visibility = "unlisted"
+++

# How to keep your work on a board

This guide shows you how to keep a project's open work as files in its own repository, and see it on a board in a browser. Each piece of work is a markdown file. You say who has it, what it waits on and how it ended, and the board works out where it stands.

It needs the `beet` binary, which the [first tutorial](/docs/tutorials/guestbook-scenes) installs. You will add these files to your repository, beside what is already there:

```text
main.bsx
templates/Layout.bsx
actors/robin.md
issues/index.md
issues/order-paint.md
issues/paint-shed.md
```

Where the repository holds a site of yours already, ie one from [a folder of markdown](/docs/how-to/markdown-site), keep its `main.bsx` and `templates/Layout.bsx`, and [put the board on it](#put-the-board-on-a-site-you-have) instead.

If the folder is in a git repository, first add `.beet/` to its `.gitignore`. Beet makes that folder beside yours, and it holds what your files compile into.

## Write the work down

`issues/index.md` is the whole project, and the board shows what is beneath it:

```md
+++
title = "The shed"
description = "What is left to do on the shed."

[Issue]
+++
```

Every other file in `issues` is a piece of work, with an `[Issue]` table even where there is nothing to put in it. This is `issues/order-paint.md`:

```md
+++
title = "Order the paint"
description = "Two liters, for outdoors."

[Issue]
assignee = "actors/robin.md"
+++

The shop on the corner closes at noon on Saturdays.
```

And `issues/paint-shed.md`, which can't start before the paint is here:

```md
+++
title = "Paint the shed"
description = "Two coats, on a dry weekend."

[Issue]
awaits_issues = ["./order-paint.md"]
+++
```

Whoever has a piece of work has a file too, a person or an agent. This is `actors/robin.md`:

```md
+++
title = "Robin"

[Actor]
kind = "person"
+++
```

An agent's says `kind = "agent"`.

## Serve the board

`templates/Layout.bsx` is what every page is drawn inside. The header shows a page's title and description, and `<IssueBoard/>` draws the board of what is beneath it:

```jsx
<!-- templates/Layout.bsx -->
<PageShell flow=ShellFlow::Document>
	<Header/>
	<main>
		<FrontmatterHeader body=FrontmatterBody{title: true, description: true}/>
		<slot/>
		<IssueBoard/>
	</main>
	<Footer/>
</PageShell>
```

`main.bsx` serves the two folders, and adds a command that checks them and one that explains them:

```jsx
<!-- main.bsx -->
<RuntimeConfig title="The Shed" description="What is left to do"/>
<CliServer always=true {CallOnReady}>
<Router {HelpHandler}>
	<Route path="check" {Check}/>
	<Route path="schema" {Schema}/>
	<Route path="serve" {HttpServer{port:8080}}>
		<Router {(Layout(Document("templates/Layout.bsx")), Theme{color:"#2f6f4f"})}>
			<ClientIoRoute/>
			<RoutesFolder src="issues"/>
			<Route path="actors"><RoutesFolder src="actors"/></Route>
		</Router>
	</Route>
</Router>
</CliServer>
```

Start it, and open `http://127.0.0.1:8080`:

```sh
beet serve --watch
```

The paint is under "Doing" and the painting is Blocked, saying what it waits on and who has that. Leave the page open while you work, since each save shows by itself.

### Put the board on a site you have

One layout is drawn inside another, so the board's holds only what the site's doesn't. Write it as `templates/Board.bsx`:

```html
<FrontmatterHeader body=FrontmatterBody{title: true, description: true}/>
<slot/>
<IssueBoard/>
```

Then add the two folders to the `<Router>` of your own `main.bsx`, beside its `<RoutesFolder src="routes"/>`, and the two commands where it has none:

```html
<Route path="work" {Layout(Document("templates/Board.bsx"))}><RoutesFolder src="issues"/></Route>
<Route path="actors"><RoutesFolder src="actors"/></Route>
<Route path="check" {Check}/>
<Route path="schema" {Schema}/>
```

The board is then at `/work`, in the site's own header and sidebar.

## Change what is there

Every change is an edit to a file, and the board never changes one.

- **Take a piece of work** by writing yourself as its `assignee`.
- **Finish it** with `outcome = "completed"`, saying what came of it in the body if that is worth keeping. What waited on it is then free to start.
- **Drop it** with `outcome = "canceled"`, or `outcome = { superseded = "./other.md" }` where another took its place. Neither frees what waited on it, which is yours to change.
- **Split it** by adding a folder of its name beside it. The files in `issues/paint-shed/` are the parts of `issues/paint-shed.md`, whose card then opens a board of its own and counts how many are done.
- **Ask somebody** by writing the question as a piece of work assigned to them, and having what needs the answer wait on it. The answer goes in that file, beneath `## Outcome`, with `outcome = "completed"`, and the page of what waited on it links there.
- **Send it back** by taking its `outcome` out and saying in the file what is still wrong.
- **Leave it a draft** with `draft = true` beneath its title, while you are still writing it.
- **Ask for a yes** before it starts with `awaits_review = ["actors/robin.md"]`. Whoever is named reviews it: they move their name to `reviewed_by`, write what they want changed and leave their name where it is, or end it with `outcome = "rejected"` and why.

A path starting with `./` or `../` is relative to the file it is written in, and any other starts from the folder holding `main.bsx`.

## Read the board

| A card says | When |
| --- | --- |
| Ready | nobody has it and nothing is in its way |
| Draft | somebody is still writing it down |
| To review | it needs a yes before it starts, and the card names whose |
| Assigned | somebody has it, whether or not they have begun |
| In progress | it has parts, and some are still open |
| To verify | it has parts and all of them have ended, so somebody checks the whole and ends it |
| Blocked | it waits on something that isn't completed, or is part of something with a yes to come, which the card names |
| Broken | its file has a mistake in it, which the card names |
| Done | it has an outcome |

The links above the columns choose what is shown, by state or by who has it or is to review it. "Every piece of work" shows the parts of everything in one board.

Pressing a card opens its own page: what you wrote, then the board of its parts, or where it stands, who reviewed it, what it waited on and what waits on it. The page of a person or an agent shows what they have and what they are to review.

## Check it

`beet check` reads every file and names each mistake, ie two pieces of work waiting on each other, or a path to a file that isn't there:

```sh
beet check .
```

It exits with a failure where it finds one, so it can run before each commit.

`beet schema Issue` explains everything an `[Issue]` table takes, and `beet schema Actor` an `[Actor]` one.

## Give work to an agent

An agent works from the same files. Give it a file in `actors`, write it as the `assignee` of what it should do, and tell it how the folder works wherever it reads its instructions, ie `AGENTS.md`:

```md
Open work is in `issues/`, a file each. Yours are those whose `assignee` is `actors/claude.md`. Take only what has nothing open in `awaits_issues` and nobody in `awaits_review`. When one is done, say what you did beneath `## Outcome`, add `outcome = "completed"` to its `[Issue]` table and run `beet check .`. To ask me something, write it as an issue assigned to `actors/robin.md`. To suggest some work, write it as an issue with `awaits_review = ["actors/robin.md"]`.
```

Nothing starts the agent for you. It finds its work the next time you start it. Its page shows its file as it is written, where a person's is laid out, since an agent's file may hold all it is told to do.

If you work while it does, give it a copy of the repository of its own:

```sh
git worktree add ../shed-claude -b claude
```

Two of you never clash over pieces of work, each being a file of its own. Over the project's other files you do, since whoever saves last wins, and a commit takes in whatever the other has half written. What it has done, and what it asks you, shows on your board once you merge its branch, and it sees your answer once it merges yours.

## Where to go from here

- [How to make a site from a folder of markdown](/docs/how-to/markdown-site) explains the layout, the theme and the header.
- [Beetmania's cook-off](https://github.com/mrchantey/beet/tree/main/examples/beetmania/routes/contest) is a larger board made the same way, on a site that does more than show it.
