+++
title = "beet_thread"

[RouteMeta]
visibility = "unlisted"
+++

# beet_thread

`beet_thread` keeps conversations between actors. A `Thread` is posts by actors, people, agents or the system on equal footing, each a document of the thread's folder, so a thread of people alone needs nothing an agent brings and an agent is one more participant whose turn is an action.

Because a turn is an action, a thread's behavior is ordinary [beet_action](/docs/crates/beet_action) control flow: a `Sequence` takes turns one at a time, a `Parallel` lets actors speak at once. An agent's tools are the routes of its own `Router`, so giving it a capability means mounting another route, and a multi-agent system is more actors in the tree rather than a different architecture.

An agent can be a document of its own, its model, instructions and tools in one file. A thread runs it by naming the file, `<Instance document="actors/warrior.bsx"/>`, so one definition works in many threads at once, each hearing only its own, and an edit reaches it from its next turn.

A thread is held by what runs its behavior: a `RunThread` for the runtime's life, a `ThreadRoute` for one request, run as a function, or a `HoldThread` for the url a person navigates to, running while anyone sits in it and stopping a linger after the last of them leaves. A page's `PageWindow` is a window onto the thread its request selects, so two people on one url each have their own view and composer, and an http `GET` of it reads the store and changes nothing.

The folder keeping a package's threads says who reads them, `<DocFolder path="threads" read="members"/>`, in the words a collection's grants use: `anyone`, `signed-in`, `members`, `role:<name>` or `nobody`. Every page of a thread asks it, in a browser, a terminal or a tab, and shows anybody else one line saying the thread is closed to them. A folder that says nothing, and a thread written in a page, are for whoever runs the package, at their own terminal or signed in as its operator. Its backup keeps that word: in the space of a group's package, which every member reads, a folder read by fewer is backed up once its author says who may read the backup, `backup_read="members"`, and `beet check` names one going without. `beet check` also says where to keep a thread written in a page that is served.

Every word of the model, from seed and session to window, turn, editing, compaction and lineage, is defined once in the crate's `table` module docs.

```rust
# use beet_core::prelude::*;
# use beet_thread::prelude::*;
# async fn run() -> Result {
let replies = Post::run_oneshot(children![
	(Actor::PERSON, children![PostText::new("hi")]),
	(Actor::AGENT, MockPostStreamer::default()),
])
.await?;
# Ok(())
# }
```

Providers include OpenAI, Claude, Gemini and Ollama, plus a mock provider for tests, and replies can be streamed or collected in one go.
