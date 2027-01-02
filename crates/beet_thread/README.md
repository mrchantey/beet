# beet_thread

Conversations between actors, kept as records.

A [`Thread`] is a conversation: [`Post`]s by actors, people, agents or the system on equal footing, each a document of the thread's folder. People post to each other with no agent around, and an agent is one more actor whose turn is an action, so the same machinery is a group chat, a person working with an agent or a fleet of agents working together. Actor is the word for almost everything a thread does, since people and agents use the same interface: each posts, takes turns, is interrupted, joins and answers a choice alike, and person or agent names only what is truly one's alone, ie a person's typing and voice or an agent's model and tool calls. Every word of the model, from thread and seed to the store's partitions, a post's content, window, session, turn, the three shapes, editing, compaction and lineage, is defined once in the [`table`] module docs.

A thread entity is a window onto one stored thread, named by its store path, `<Thread {(Sequence, MountThreadStore{path:"threads/chat"})}>`, a document of the package whose folder `threads` is given a store of its own, ie `<DocFolder path="threads" store=$entity:threads partition="Child" read="members"/>` beside a `<SqliteStore bx:ref="threads" path="threads.db"/>`. A [`RunThread`] holds one for a runtime's life, a [`ThreadRoute`] runs one as a function, a request in and an answer out, and a [`HoldThread`] holds one for the url a person navigates to, its behavior running while anyone sits in it, as `examples/thread/held_chat.bsx` does. A page's [`PageWindow`] is a window onto the thread its request selects, so every surface on the url has its own view and composer, and an http `GET` of it reads the store and changes nothing. Whom a page shows a thread is the folder's `read` to say ([`ThreadReaders`]), the same as html, as data, over ssh and in a tab: anybody else is told it is closed to them, in the same words whether or not there is one, and a thread written in a page, kept by no folder, is whoever runs the package's alone. A browser tab takes part in the same thread where the route takes tabs (`ThreadTabs`, the operator's alone unless it says otherwise, anyone else who may read it following along): the page boots an entry of its own whose window is a `TabWindow`, which the server sends what is shown and asks for what is pressed, as `examples/thread/group_chat.bsx` does. An agent is written in the thread it works in or as a document of its own, `<Instance document="actors/warrior.bsx"/>`, one definition then at work in any number of threads, each hearing its own alone ([`ActorInstance`]), as `examples/thread/two_caves.bsx` does. An agent's tools are the routes of its own [`Router`], each named by its route path, and a [`RouteTool`] makes a tool of a route in the surrounding url space. An agent holding a conversation longer than its model's context carries a [`Compact`], another thread summarising for it, as `examples/thread/long_chat.bsx` does. Voice, an actor taking its turn spoken over a realtime conversation with a provider, is audio on these same words: an agent carrying a [`RealtimeStreamer`] beside its text streamer speaks while voice is on in its thread, turned on by `--voice`, a page's `voice` param or the voice bar beside the composer, as the [`realtime`] module docs define. Speech outside a conversation, a line spoken or a clip transcribed, is `beet_av`'s speech seam, which [`ModelSpeechSynth`] and [`ModelSpeechRecognizer`] implement over OpenAI's audio api and any server speaking it, a local Kokoro among them.

Providers: OpenAI, Claude, Gemini and Ollama, plus a mock provider for tests, each named by one word of the same scene, `<ModelStreamer provider="Anthropic"/>`, its key a record of the secret store ([`ModelStreamer`]). Claude is driven over Anthropic's own Messages API ([`MessagesStreamer`]), so its thinking is kept and read again, a conversation is read from its prompt cache and a refused request is retried on another model, the reply's record naming the one that wrote it. Replies can be streamed or collected.

```rust
use beet_core::prelude::*;
use beet_thread::prelude::*;

# async_ext::block_on(async {
let replies = Post::run_oneshot(children![
	(Actor::PERSON, children![PostText::new("hi")]),
	(Actor::AGENT, MockPostStreamer::default()),
])
.await
.unwrap();
replies[0].to_string().xpect_eq("you said: hi");
# });
```

[`Thread`]: https://docs.rs/beet_thread/latest/beet_thread/table/struct.Thread.html
[`Post`]: https://docs.rs/beet_thread/latest/beet_thread/table/struct.Post.html
[`RunThread`]: https://docs.rs/beet_thread/latest/beet_thread/prelude/struct.RunThread.html
[`ThreadRoute`]: https://docs.rs/beet_thread/latest/beet_thread/prelude/struct.ThreadRoute.html
[`HoldThread`]: https://docs.rs/beet_thread/latest/beet_thread/prelude/struct.HoldThread.html
[`PageWindow`]: https://docs.rs/beet_thread/latest/beet_thread/prelude/struct.PageWindow.html
[`Router`]: https://docs.rs/beet_router/latest/beet_router/prelude/struct.Router.html
[`RouteTool`]: https://docs.rs/beet_thread/latest/beet_thread/prelude/struct.RouteTool.html
[`Compact`]: https://docs.rs/beet_thread/latest/beet_thread/prelude/struct.Compact.html
[`ActorInstance`]: https://docs.rs/beet_thread/latest/beet_thread/prelude/struct.ActorInstance.html
[`table`]: https://docs.rs/beet_thread/latest/beet_thread/table/
[`RealtimeStreamer`]: https://docs.rs/beet_thread/latest/beet_thread/realtime/struct.RealtimeStreamer.html
[`realtime`]: https://docs.rs/beet_thread/latest/beet_thread/realtime/
[`ModelStreamer`]: https://docs.rs/beet_thread/latest/beet_thread/prelude/struct.ModelStreamer.html
[`MessagesStreamer`]: https://docs.rs/beet_thread/latest/beet_thread/prelude/struct.MessagesStreamer.html
[`ModelSpeechSynth`]: https://docs.rs/beet_thread/latest/beet_thread/prelude/struct.ModelSpeechSynth.html
[`ModelSpeechRecognizer`]: https://docs.rs/beet_thread/latest/beet_thread/prelude/struct.ModelSpeechRecognizer.html
[`ThreadReaders`]: https://docs.rs/beet_thread/latest/beet_thread/prelude/struct.ThreadReaders.html
