+++
title = "A guestbook from a scene"

[RouteMeta]
visibility = "unlisted"
+++

# A guestbook from a scene

In this tutorial we will build a guestbook that people can sign, and serve it over the command line, over HTTP and on a terminal surface. By the end you will have a running tool described entirely by one file of markup, with no Rust project anywhere.

## Install the engine

Beet ships as a binary that links a library of capabilities and no behavior at all. On 64-bit Linux, download it:

```sh
curl -fL "https://beet.org/runtime/beet-full?machine=$(uname)-$(uname -m)" | tar xz
```

That leaves one file, `beet`, in the directory you ran it in. Put it where your shell looks for commands:

```sh
sudo mv beet /usr/local/bin/
```

Anywhere else, compile it yourself. You need [Rust](https://rustup.rs), a C compiler, CMake and about 4 GB of disk, and it takes about twenty minutes on four cores:

```sh
cargo install --locked beet-cli
```

Where the released version does not install, [build it from source](https://github.com/mrchantey/beet#from-source) instead. Nothing after this in the lesson compiles.

Now make a directory for the guestbook and move into it:

```sh
mkdir guestbook
cd guestbook
beet --help
```

There is nothing here to run yet, so `beet` says what it is and lists its flags.

## Write the smallest tool that runs

Create a file called `main.bsx` with this in it:

```jsx
<CallOnReady {CliServer}>
<Router>
	<Route path="/" {FixedPage}>
		<h1>Guestbook</h1>
		<p>Nobody has signed yet.</p>
	</Route>
</Router>
</CallOnReady>
```

Run it:

```sh
beet
```

```text
INFO Get / -> 200 OK in 3 ms

Guestbook

Nobody has signed yet.
```

The page goes to stdout and everything else, a log line each, to stderr. If yours prints `DEBUG` lines too, it was built from source without `--release`: run `export RUST_LOG=info` to leave them out, as every listing below does.

Notice that we never told `beet` where to look. It walks up from the current directory until it finds a `main.bsx`, builds it, and lets the tree run itself. Notice too that the heading is drawn large and in color: the page was rendered for a terminal, not converted for one.

Mistype a tag and `beet` says so. Change `<Route path="/" {FixedPage}>` to `<Rout path="/" {FixedPage}>`, its closing tag too, and run it again: a line names the place and the tag it thinks you meant. Change it back before going on.

## Give the book somewhere to write

A guestbook needs a list of entries, a way to add to it and a way to read it back. Replace the contents of `main.bsx` with this:

```jsx
<CallOnReady {CliServer}>
<Router>
	<FieldRoute path="sign" field="entries" verb="Push" list/>
	<FieldRoute path="list" field="entries" verb="Read" list/>
	<Route path="/" {FixedPage}>
		<h1>Guestbook</h1>
		<ul bx:for="entries" bx:key="name">
			<li>{$record:name} says {$record:message}</li>
		</ul>
	</Route>
</Router>
</CallOnReady>
```

Read the book:

```sh
beet list
```

```text
INFO Get /list -> 200 OK in 192 µs
[]
```

The book is empty, which is correct: nobody has signed. Now sign it:

```sh
beet sign --body='{"name":"Ada","message":"hello"}'
```

```text
INFO Get /sign -> 200 OK in 223 µs
[{"name":"Ada","message":"hello"}]
```

The route answered with the book, so we can see the signature landed. Now read it back:

```sh
beet list
```

```text
INFO Get /list -> 200 OK in 196 µs
[]
```

Empty again. Notice that each `beet` command is a whole process: it starts, answers one request and exits, taking the entries with it. Nothing is wrong, and nothing was lost that was ever meant to be kept. We simply have not yet given the book anywhere to live longer than a command.

## Keep the process alive

Add an HTTP server beside the CLI one:

```jsx
<CallOnReady {(CliServer, HttpServer{port:8080})}>
```

The rest of the file stays exactly as it was. Now start the tool as a server:

```sh
beet --server=http
```

```text
INFO Mini HTTP server listening on http://127.0.0.1:8080
```

The process stays up. `--server` names the servers to start, and without it `beet` starts every one the file lists. A command naming a route, ie `beet list`, starts the command line's alone, so it runs beside this one.

Open a second terminal, leave the first one running, and sign the book twice:

```sh
curl -X POST -H 'content-type: application/json' \
  -d '{"name":"Ada","message":"hello"}' localhost:8080/sign
curl -X POST -H 'content-type: application/json' \
  -d '{"name":"Grace","message":"first computer bug"}' localhost:8080/sign
```

```text
[{"name":"Ada","message":"hello"}]
[{"name":"Ada","message":"hello"},{"name":"Grace","message":"first computer bug"}]
```

Each signature comes back with the book it joined. Read it back on its own:

```sh
curl localhost:8080/list
```

```text
[{"name":"Ada","message":"hello"},{"name":"Grace","message":"first computer bug"}]
```

Both signatures are there, and this time they stayed. Now ask for the page instead of the data:

```sh
curl localhost:8080/
```

```text
<h1>Guestbook</h1><ul><li>Ada says hello</li><li>Grace says first computer bug</li></ul>
```

Notice that we did not write a template for that list. `bx:for="entries"` binds the `<ul>` to the same `entries` the two routes address, and the `<li>` inside it is the shape of one row. One list, three views of it: a JSON route, an HTML page, and the terminal render we started with.

## The same tool on a terminal surface

Stop the server with Ctrl-C. Add a terminal server to the same line:

```jsx
<CallOnReady {(CliServer, HttpServer{port:8080}, TuiServer)}>
```

Run it:

```sh
beet --server=tui
```

The guestbook takes over the terminal, heading and entries drawn as a live surface. Press Ctrl-C to leave.

Notice which part of the file changed to make that happen: one word, in the list of servers. The routes did not learn that a terminal exists, and the page did not learn to be a terminal surface. A server is a way in and out, and the tool behind it is the same tool.

## Reshape it while it runs

This is the part worth slowing down for. Start the server again, this time watching the file:

```sh
beet --server=http --watch
```

Sign it once from your second terminal so there is something on the page:

```sh
curl -X POST -H 'content-type: application/json' \
  -d '{"name":"Ada","message":"hello"}' localhost:8080/sign
curl localhost:8080/
```

```text
<h1>Guestbook</h1><ul><li>Ada says hello</li></ul>
```

Now, with the server still running, edit `main.bsx`. Change the heading and add a line under it:

```jsx
	<Route path="/" {FixedPage}>
		<h1>Ada's Guestbook</h1>
		<p>Leave a note.</p>
		<ul bx:for="entries" bx:key="name">
			<li>{$record:name} says {$record:message}</li>
		</ul>
	</Route>
```

Save the file and watch the first terminal:

```text
INFO Mini HTTP server listening on http://127.0.0.1:8080
```

The file was compiled again and the server restarted from it. Ask for the page again:

```sh
curl localhost:8080/
```

```text
<h1>Ada&apos;s Guestbook</h1><p>Leave a note.</p><ul></ul>
```

A browser can follow along. Add two lines, one inside the router and one inside the page, then save and open `http://127.0.0.1:8080`:

```jsx
<Router>
	<ClientIoRoute/>
	<FieldRoute path="sign" field="entries" verb="Push" list/>
	<FieldRoute path="list" field="entries" verb="Read" list/>
	<Route path="/" {FixedPage}>
		<ClientIoScript/>
		<h1>Ada's Guestbook</h1>
```

Change the heading again and save. The open page changes by itself: `<ClientIoRoute/>` tells whoever listens that the file changed, and `<ClientIoScript/>` is the page listening.

The running tool reshaped itself around each edit. You did not stop it, rebuild it or redeploy it, because there was nothing to rebuild: the tool is the file, and the file changed.

Notice the other thing that happened. The list is empty. Ada's signature was in memory, the scene was rebuilt from its source, and memory went with it.

## Let the book remember

Stop the server, and add one line above the router:

```jsx
<JsonTableStore path=".records" {UserTableStore}/>
<Router>
```

Now sign the book from the command line and read it back, each a process of its own:

```sh
beet sign --body='{"name":"Ada","message":"hello"}'
beet list
```

```text
[{"name":"Ada","message":"hello"}]
[{"message":"hello","name":"Ada"}]
```

The book outlived the command that signed it. The line names a place to keep things, a folder called `.records`, and `{UserTableStore}` says that what is written while the scene runs belongs there. The routes and the page didn't change. Start the server again, edit the heading, stop it, start it once more, and Ada is still on the page.

## What you have built

You have built a guestbook that signs, lists and renders itself, serves the same routes over three interfaces, and rewrites itself while running, out of one file and no code.

Your directory has gained a `.beet` folder beside `main.bsx`. It holds what `beet` compiles your file into, along with any edit made from inside a running tool. `.records` holds the signatures. If you keep the directory in git, add `.beet/` and `.records/` to its `.gitignore`.

You have also found its edge. The guestbook can push, read, render and remember because those are words the engine ships, and it can do nothing the engine has no word for.

Next, [Teach it new words](/docs/tutorials/guestbook-scripts) adds behavior the scene has no vocabulary for, without recompiling anything. To open what you make on a phone, or let others write in it, read [How to share a list between devices](/docs/how-to/shared-list). The page is plain because nothing styles it yet: [How to make a site from a folder of markdown](/docs/how-to/markdown-site) gives pages a header, a sidebar and a color, and [beetmania](https://github.com/mrchantey/beet/tree/main/examples/beetmania) is a larger site made the same way.
