//! Threads: conversations kept as documents, and the windows that show and
//! run them.
//!
//! A thread is a conversation the way a group chat is one: people post to
//! each other and open sub-threads whether or not an agent is around, and an
//! agent is one more participant. Every word below holds for a thread with no
//! agent in it, and each is defined here once; every other page cites this
//! one.
//!
//! # Records
//!
//! - **Thread.** A conversation: a folder of documents, its posts in the
//!   order they were made ([`Thread`], its folder named by its [`ThreadId`]).
//! - **Actor.** A participant, a person, an agent or the system, all on equal
//!   footing ([`ThreadActor`], its [`ActorRole`]). People and agents post, take
//!   turns, are interrupted, join and answer choices the same way, so actor
//!   is the word for almost everything here; person or agent names only
//!   what is truly one's alone, ie a person's typing and voice, an agent's
//!   model and its tool calls. An actor is a document; it is an entity only
//!   as behavior, the action that takes its turn, written in place or an
//!   instance of a document of its own (`ActorInstance`), and one a scene
//!   writes is an [`Actor`] or a [`Participant`] until its thread is entered.
//! - **Participant.** An actor listed on a thread's own document with the
//!   part it plays to a model ([`Participants`]): written as it is added or
//!   first speaks, so a window knows the cast without reading the posts.
//! - **Post.** One document of a thread, by one actor ([`Post`]): a
//!   message, a reasoning step, a tool call, its output, or a log of
//!   something that happened, which is its content (Posts, below).
//! - **Seed.** The posts a template opens a new thread with, authored as
//!   posts beneath its actors, ie `<PostText text="be brief"/>`, each credited to
//!   the actor it is beneath. It is written once, by the entry creating the
//!   thread, as the thread's first posts, and the thread's document names the last
//!   of them ([`Thread::seed`]); nothing else marks them. A template is built
//!   on every entry, so an entry continuing a thread discards its seed unread,
//!   and an edited seed reaches a new thread only (`--new`).
//!
//! Anything persisted names a post of its own
//! thread by id and another thread, or a post of one, by the path of its
//! document, never by `Entity`.
//!
//! # The store
//!
//! The store path names the thread. `MountThreadStore{path:"threads/coach/{claim}"}`
//! fills each `{param}` from the request entering the thread, a greedy path
//! param as the path it captured joined with `/`, so a filled path may nest.
//! The filled path is the key: the newest thread there continues, `--new`
//! starts another and `--thread=<id>` names one ([`ThreadEntryParams`]).
//! Nothing matches on metadata. A param value holding a `..` segment, a
//! leading `/` or nothing is refused, naming the param, so no request reaches
//! outside the mount's own prefix. A mount declaring `new:true` persists and
//! never continues: every entry behaves as `--new`.
//!
//! A thread's documents are documents of its package, in the folder a mount's
//! path begins with, which a [`DocFolder`](beet_net::prelude::DocFolder)
//! gives a store of its own ([`ThreadStore`]). A mount no such folder keeps is
//! refused, naming the fix. The folder decides what keeps them, who reads
//! them (`read="members"`, asked by every page showing one,
//! [`ThreadReaders`]), how often they are backed up and that each thread is a
//! partition of its own, `partition="Child"`. `JsonTableStore` is the naive store, for trying things
//! in a small binary, for a browser tab and for a thread written by hand; a
//! thread that grows wants a native database. One keeping no indexes, ie an
//! account's own records, is taken with a warning, since it finds a thread or
//! a reply by reading every document. Which end of a declared store a launch
//! reaches is `beet_net`'s and `beet_infra`'s to say, in their READMEs.
//!
//! A thread is a folder directly beneath that one, named by its id, its own
//! isolated database. No query or atomic batch spans two threads. A folder of
//! any other name is no thread: a listing warns of it and passes over it.
//!
//! | document | holds |
//! | --- | --- |
//! | `threads/<thread>/index` | the [`Thread`], its name the title, and its [`Participants`] |
//! | `threads/<thread>/actors/<actor>` | a [`ThreadActor`], its name the title |
//! | `threads/<thread>/posts/<post>` | a [`Post`], its content, its author and, where a model wrote it, its [`ResponseMeta`] |
//!
//! Every document names who it is by and what it is called in the
//! [`DocMeta`](beet_ui::prelude::DocMeta) any document has, a post's author
//! the path of their document, `../actors/ann`. A document holding what this
//! runtime cannot read is refused by its path, and nothing is ever removed
//! for being unreadable.
//!
//! The store's own partition keeps a copy of each index, found by the path
//! its thread is mounted at (`thread_by_mount`), so a mount's newest is one
//! reverse scan of one row, apart from any mount nested beneath it. Creating a thread writes its actors
//! and seed and then its index, so a listed thread is whole and a crash
//! between the two leaves one its folder lists as it next opens. A write is a document, never a
//! rewrite of the thread, so two writers on one thread never erase each
//! other.
//!
//! A component too long for its row, and the bytes of every file a post
//! holds, is kept in the folder's blobs and read back with it, whatever its
//! type.
//!
//! Who may open a page of a thread is the page's to say. Nothing in the store
//! asks who a caller is: a thread's participants are who has spoken in it,
//! not who may.
//!
//! - **Keys.** A `ThreadId` and a `PostId` are typed `Tid`s, so an id carries
//!   its time and orders by it; a post's is minted after the newest post its
//!   window knows. An `ActorId` is its document: a name in the thread's
//!   `actors/`, by default the actor's own in kebab-case, or the path of one
//!   its package holds, whom every thread calls the same. Two actors of one
//!   id in a scene are refused.
//!
//! # Posts
//!
//! A post is a document: its [`Post`], which only a post has, beside the
//! components any document may carry, each by its def id. One of them is its
//! content, named by [`Post::content`], and any other is metadata. Its id is
//! its document's name, which carries its time, and its folder is its thread,
//! so it stores neither:
//!
//! ```json
//! {"$type": "org.beet.document",
//!  "org.beet.core#docMeta": {"authors": ["../actors/ann"]},
//!  "org.beet.thread#post": {
//!    "content": "org.beet.thread#postText", "status": "completed"},
//!  "org.beet.thread#postText": {"text": "hi"}}
//! ```
//!
//! - **Status.** `in_progress` while it streams, then `completed`,
//!   `interrupted` where it was closed with nothing more to come, by an
//!   interrupt or by a branch leaving its call's answer with the parent, or
//!   `deleted`.
//! - **Subject.** The post this one is about: the call an output answers, the
//!   post edited or deleted, the last post a compaction covers, the post a
//!   [`PostText`], [`PostLink`] or [`Attachments`] replies to.
//! - **Origin.** What a post said elsewhere was brought from, ie a chat
//!   product's message, unique to it and shared by the posts it became
//!   ([`Post::origin`]), or the call whose tool answers with words from outside
//!   ([`AnswersFromElsewhere`](crate::prelude::AnswersFromElsewhere)). A post
//!   said here has none, and stores no field.
//! - **Index.** Three serve the reads: `post_by_subject` over its subject,
//!   `post_by_content` over its content then its first author, and
//!   `post_by_origin` over its origin.
//! - **Content.** What the post is, a component of any crate's implementing
//!   [`PostContent`], whose [`ContentTraits`] say what a reader must know of
//!   it: whether it is a log, whether a model reads it as a note, which
//!   field its words stream into. A type this runtime never heard of reads as
//!   a log. A post naming a content it does not hold is refused.
//!
//! | content | its fields | a model reads | a view shows |
//! | --- | --- | --- | --- |
//! | [`PostText`] | `text` | its text, in its author's role; interrupted, its whole text then a note saying so, empty, the note alone | its text, empty and interrupted `(interrupted)` |
//! | [`PostLink`] | `url`, `media_type`, `file_stem`? | an image as an image by url; on open responses any other as a file by url, on completions a video as `[Video: <url>]` and any other as its url in text, on messages a pdf as a document and any other as its url in text | its url |
//! | [`Attachments`] | `files`, each `blob` and `file_stem`? | its bytes (Bytes, below): an image as an image; on open responses any other as a file, on completions a text file as its text and any other as a line naming it, on messages a png, jpeg, gif or webp image of 10 MB at most once encoded as an image, a pdf as a document, a text file as its text and any other as a line naming it | its media type and size |
//! | [`Refusal`] | `text` | its text, in its author's role | its text |
//! | [`ResponseError`] | `text` | its text, in its author's role | its text, as an error |
//! | [`Reasoning`] | `text`, `replay`? | on messages the model it was asked of, unless what that model had read has changed since, as its provider wrote it (Reasoning, below); anyone else nothing | its text, empty no row |
//! | [`ReasoningSummary`] | `text` | nothing, whoever wrote it | its text, empty no row |
//! | [`ToolCall`] | `name`, `call_id`, `arguments` | the reading agent's own as a call; another's with its output as one message in the author's role | its arguments |
//! | [`ToolOutput`] | `call_id`, `text`, `failed`?; its files an [`Attachments`] beside it; `subject` its call | for the reading agent's own call, its output at once after the call, its files as content parts on open responses and on completions as the output's text then one user message holding them all, on messages within one user message holding the outputs of every call the response made, its files inside its result, a failed or interrupted one marked an error and its files left out; for another's, part of the call's message | its text, then each file's line |
//! | [`SessionOpened`] | `spawned_by`? | a join's note (Sessions) | `── Coach joined ──` |
//! | [`PostEdited`] | `was`, the components as they were; `subject` the post | a note where the change was made, `<system>Ann edited a post from 2026-11-20T09:10Z.</system>`, the time the post's own | no row: the post shows its new body and that it was edited |
//! | [`PostDeleted`] | none; `subject` the post | a note as an edit's | no row: the post shows that it was deleted, with no body |
//! | [`Compaction`] | `text`, `from`, `previous`, `seed`; `subject` the last post it covers | its author's newest, unless stale, as a note opening its context (Contexts and compaction); no other | a divider saying how far it covers |
//! | [`VoiceOpened`], [`VoiceClosed`] | none | nothing | `── Ann turned voice on ──`, `── Ann turned voice off ──` ([`realtime`](crate::realtime), "Voice on and off") |
//! | [`VoiceReconnecting`] | none | nothing | `── Coach is catching up, reconnecting ──` ([`realtime`](crate::realtime), "Compaction" and "Reconnects") |
//! | [`ModelChanged`] | `from`, `to`, the models, `replay`? | on messages the model first asked, as its provider wrote it; anyone else nothing | `── large declined, small answers instead ──` |
//! | [`Choice`] | `question`, `details`?, `options`, each `id`, `label` and `consent`?; `subject`? what it is about | nothing | its question and options, its details beneath (Choices, below) |
//! | [`Chosen`] | `option`; `subject` the choice | nothing | the option chosen |
//! | any other said, ie a whole scene or a downstream's own | its type's fields | the document rendered as the media type the agent reads ([`RenderRich`](crate::prelude::RenderRich)), Markdown unless it says, the same bytes every turn | a line naming it, by its title where it has one |
//! | any other log, or one this runtime never heard of | its type's fields | nothing | a divider naming its type |
//!
//! A post's **role** is relative to the agent reading it, the same on every
//! protocol: a System actor's is a system message and a Developer's a
//! developer message, neither wrapped; the reading agent's own is native, an
//! assistant message and its calls and their outputs call items; anyone
//! else's is a user message wrapped in a
//! `<post author="Ann" author_kind="human" author_id="ann">` naming its
//! author, so a group chat's actors read apart, and a reply's names what it
//! replies to, `replying_to="Coach: We open at nine.."`, its start quoted, or
//! that it was deleted or is not in the context. Every name, and every
//! other actor's words, are escaped where they would open or close one of
//! the tags the conversation itself is written in, so nobody passes for
//! another actor or for a note. Another actor's call is never
//! sent as a call, since the reader did not make it. A note is a user message
//! whoever it is about. A blob a provider cannot carry is one line naming it
//! ([`PostFile::line`]), ie `[file: report.pdf, application/pdf, 12 KB]`.
//!
//! On messages, which has no developer role and takes a system message only
//! at its start and, on the models that allow one, after a user message, the
//! system and developer posts before anyone has spoken are the request's own
//! `system`, a later one is a system message where the model and its place
//! allow it and a note otherwise.
//!
//! # Reasoning
//!
//! What a model thought before it answered is a [`Reasoning`] post, its `text`
//! the words the provider tells of it, none where it tells none. A provider
//! whose models read their own thinking again gives it with a block only it
//! can read, the post's `replay` ([`PostReplay`]), opaque to everything
//! else. A request sends it back only to the model it was asked of, and only
//! behind exactly what that model had read when it thought it: the
//! instructions, the tools and every message before it, compared by digest.
//! An edit, a deletion, a compaction or a change of tools therefore leaves
//! out the thinking after it, and never the words said or the calls made.
//!
//! # Bytes
//!
//! A file's bytes are never in a document. A post's [`Attachments`] hold a `BlobRef` each
//! ([`PostFile`]), the bytes beside the thread in its folder's blobs
//! ([`DocBlobs`](beet_net::prelude::DocBlobs)), as a PDS holds them. They are written before the post, so a stored reference always
//! resolves, and addressed by content, so the same bytes twice in
//! a thread are one blob.
//! So they are as public as the store the folder names, a public repo's
//! included. A thread mounting nothing holds bytes in memory on its window,
//! bounded to what its contexts keep. A deleted or edited post's blob is kept,
//! since the post or its log still names it, and one nothing names is swept.
//!
//! A request is built in two steps ([`RequestBlobs`](crate::prelude::RequestBlobs)): the records answer its
//! posts, then the bytes they reference are read, so neither mapper reads a
//! store. A missing blob is the text `[file unavailable]` to the model, never
//! a failed turn. [`KeepBlobs`]`{count}` on an agent carries the newest
//! `count` blobs in its context and lists each older one as a line naming its
//! post, media type, name and size; without it every blob is carried. Records
//! are never rewritten to shrink a request. A tool may answer with bytes,
//! kept as its output's [`Attachments`], so any route answering media is a tool an
//! agent can look through; an answer of several files is one
//! `multipart/mixed` body (RFC 2046, [`Multipart`](beet_net::prelude::Multipart)),
//! split into the output's text and each file. [`KeepBlobs`] counts files,
//! whatever post holds them, and a listing names a file by its post and its
//! index there, ie `[file: cat.png, image/png, 3 B] file 2 in post 3mw..`
//! ([`PostFile::listing`]). A listed blob a tool reads back is the newest,
//! carried again. Encoding bytes for a provider,
//! base64 included, is that provider's mapper's own, and a reference is never
//! sent as a url, since a provider could not fetch it. Content too
//! long for its row whose blob is gone reads as [`LoadedPost::LOST`], and its
//! thread opens as ever.
//!
//! # Windows
//!
//! - **Window.** A thread entity, open onto one stored thread, which is the
//!   truth. It holds a contiguous run of that thread's records ending at its
//!   newest post ([`ThreadRecords`]) and reads older ones as needed
//!   ([`ThreadStore::read_older`]), writes what it posts to the store and
//!   receives what other windows post. How far back it opens is its
//!   [`Reach`]: a view's window opens on enough posts to fill it
//!   ([`MountThreadStore::load`]) and holds what its reader has scrolled to;
//!   a canonical window holds at least its agents' contexts, back through
//!   each agent's newest compaction where every one compacts, else the whole
//!   thread, and always the seed; every run reaches back to the last word. A post in progress stays
//!   in memory and is stored when it completes. A view draws a row of a
//!   loaded post again only when that post changes, keeping no entity for
//!   one out of sight, and every reader of the records, a view, window sync
//!   and the flush, asks
//!   what changed since it last looked ([`ThreadRecords::changed_since`]),
//!   so its work follows the change and never the thread's length. A thread
//!   has any number of windows, on any surfaces, each with its own view and
//!   composer.
//! - **Opening.** Reading a stored thread into a thread entity without
//!   making it a window ([`Thread::open`]): the mount filled, the stored
//!   thread the request selects found and the newest posts a view shows
//!   loaded. It writes nothing, and an opened thread ([`OpenedThread`]) is
//!   no window: it receives no post and no other window sees it.
//! - **Joining.** Making a thread entity a window ([`Thread::join`]): it
//!   claims the thread, writes the seed of one it creates, posts its actors'
//!   joins, and from then on sends and receives every post. A thread entity
//!   opened and never joined, all a render made once needs, reads the store
//!   and changes nothing.
//! - **A window in a page.** A thread entity built with a page for one
//!   request ([`PageWindow`](crate::prelude::PageWindow)): opened as its page
//!   builds, so the page's first render holds its posts, and joined only
//!   when a surface will hold the page, so an http `GET` reads the store and
//!   changes nothing. Each surface on a url builds its own page, so each is
//!   a window of its own, and the page leaving, navigated from or its client
//!   gone, is its window leaving.
//! - **A tab's window.** A window in a runtime that holds no store, ie a
//!   browser tab ([`TabWindow`](crate::prelude::TabWindow)): the server keeps
//!   a page of its own for the tab, sends it what that page shows and does
//!   what the tab asks, where the route takes tabs (`ThreadTabs`). A tab is
//!   never sent what is not shown, ie a deleted post's text, and asks for what
//!   a person would press, never for a change to the records.
//! - **Window sync.** Within one runtime, a post pushed to one window's
//!   records, and any change to it, is applied to every other window of the
//!   same stored thread that loaded it at once ([`ThreadChanges`]), a post in
//!   progress included, so a reply streams in every window; a change to a
//!   post older than a window's run is dropped by it. A window joining a
//!   live one takes the posts the store may not hold yet, and every actor
//!   it holds, so a window authoring none finds the thread's User actor,
//!   and reads the rest from the store. Only a completed post is written to the store, once, by
//!   the window that authored it; a window never writes a post it received.
//! - **Behavior.** A scene holding an action on an actor, ie a `Sequence`
//!   over an agent's streamer and a person's [`UserInput`](crate::prelude::UserInput).
//! - **Canonical window.** The window holding a thread's behavior; a thread
//!   has at most one in a runtime ([`ThreadWindows`]), and every other window
//!   is a view and a composer with no behavior. Entering a thread with
//!   behavior while another window holds behavior for it is refused, naming
//!   both: two agents answering is a mistake in what was installed, never a
//!   race to resolve. A post from any window reaches the canonical window by
//!   window sync, so a person typing in a browser tab is answered, or
//!   interrupts, exactly as one typing beside it.
//!
//! A window lives as long as the scene holding it. A thread never runs and
//! never ends; its behavior is the only thing that runs, so the question is
//! how long a runtime keeps one thread's behavior running, answered once
//! per holder of its canonical window:
//!
//! - **[`RunThread`](crate::prelude::RunThread).** For the runtime's life,
//!   entered with the start request: a thread fixed in an entry.
//! - **Thread route.** For one request, to its outcome: a thread run as a
//!   function ([`ThreadRoute`](crate::prelude::ThreadRoute)), built,
//!   answered and despawned, nobody typing. It refuses a template holding
//!   a [`UserInput`](crate::prelude::UserInput), and a request for a thread
//!   whose canonical window is live answers `409`.
//! - **Held thread.** While the thread is attended, plus a linger: a thread
//!   chosen by navigating ([`HoldThread`](crate::prelude::HoldThread)),
//!   declared on a route beside its mount. The first window joining it,
//!   ie a page's, builds the behavior beneath the route and starts it, and
//!   every window after joins the same canonical window. Windows of one mount join
//!   one at a time ([`ThreadJoins`](crate::prelude::ThreadJoins)), each
//!   resolving again, so two first joins never both create a thread.
//!
//! A held thread's words:
//!
//! - **Attended.** A held thread while a window other than its canonical
//!   one is joined onto it ([`AttendeeOf`](crate::prelude::AttendeeOf)), the one
//!   fact its holder acts on.
//! - **Linger.** How long a held thread's behavior runs on once it is
//!   unattended ([`HoldUntil::Unattended`](crate::prelude::HoldUntil)), 30
//!   seconds by default, so a reload, a navigation away and back or a
//!   connection dropping for a second finds the behavior as it was.
//! - **Stopping** a behavior drops its running call: a turn in flight
//!   closes as interrupted, so what its agent had written is stored, its
//!   tool calls are cancelled, the records flushed and the build despawned.
//!   **Starting** it builds it again and runs it from its top, its agents
//!   posting joins a model reads as notes, so an agent coming back after a
//!   gap knows it. A behavior that finishes leaves its canonical window
//!   standing, running nothing, until the thread is stopped.
//! - **A tree may end itself.** The holder's rule is a default: a held
//!   thread declaring `until:Finished` is never stopped from outside, and is
//!   stopped once its behavior has finished and it is unattended. Its tree
//!   places the facts as actions:
//!   [`<Attended/>`](crate::prelude::Attended), a condition ending it
//!   between turns, [`<UntilUnattended/>`](crate::prelude::UntilUnattended),
//!   a wait a `Race` ends it mid turn with, and
//!   [`<LastWord/>`](crate::prelude::LastWord), a condition on the last
//!   word, ie an agent starting again only when it is owed an answer.
//!
//! # Entering
//!
//! Entering a thread ([`Thread::enter`]) is resolving it, then joining it,
//! a view opening it between the two. Joining is the one place that knows
//! whether a thread is created or continued, so it owns everything that
//! depends on the answer:
//!
//! - **Resolve** ([`Thread::resolve`], a [`ResolvedThread`]), reading only:
//!   1. fill the mount's path from the request, refusing an escaping value;
//!   2. find the stored thread (`--thread`, `--new`, the mount's `new`, else
//!      the newest the mount lists), none when joining creates it.
//! - **Open** ([`Thread::open`]), reading only: load the newest stored posts
//!   a view shows, with no seed, the scene's actors waiting for the join.
//! - **Join** ([`Thread::join`]):
//!   3. claim the thread, refusing a second canonical window, and creating
//!      it: record `spawned_by` and `branch_of`, and for a fresh thread
//!      write each seed post without its text yet (a document, a route's answer)
//!      in author order and keep the scene's seed posts;
//!   4. continuing, or branching, which continues its parent's history:
//!      drop the scene's seed posts, reading no seed source and calling no
//!      seed route;
//!   5. load the stored posts the window opens on, merged into what it
//!      opened, take a live window's unstored ones, post a join for each
//!      actor present that no other window of the runtime holds
//!      ([`PresentActors`]), then post what the entry brings, its
//!      [`EntryPosts`], else its message. Continuing in the canonical window,
//!      each tool call the last runtime left without an output is first
//!      answered as interrupted, and its agent owed the turn (Posting and
//!      turns).
//!
//! A caller naming the thread itself, ie the one a canonical window is
//! already on, sets it on the resolved thread, so no param is rewritten.
//!
//! A seed source is resolved by the entry creating its thread and by nothing
//! else, so building a template reads no file and calls no route. The window
//! keeps the [`ThreadEntry`] it was entered with, so its behavior reads the
//! request too, ie the param naming what the thread is about.
//!
//! A request's message belongs to the request:
//! `ThreadRoute{source:Document(".."), message:"review {document}", actor:"ann"}`, each
//! `{param}` filled from the request and posted after the joins, on every
//! request. Without `actor` its author is the first actor of role User the
//! scene authors, and a thread holding none fails the request.
//!
//! **Entry posts** ([`EntryPosts`]) are what was said elsewhere, ie in a chat
//! product, brought by the request in place of a message, or to a window
//! already open ([`EntryPosts::apply`]): text and files by an author the
//! scene need not name, who is added to the thread as they first speak and
//! joins as any actor does. They land in one step, and a thread takes those
//! of one origin once, however often it is told of them.
//!
//! # Sessions
//!
//! - **Session.** An actor's stay in a thread, from its join to its last post
//!   before its next join. A session belongs to an actor, never to a window
//!   or a runtime, so several people, and agents that come and go, each have
//!   their own.
//! - **Join.** A [`SessionOpened`] post authored by the actor joining, the
//!   only session post, carrying the entry's `spawned_by`. Entering joins
//!   every actor the scene authors whose role is not System; a System actor
//!   authors seeds and never joins, and nothing creates one on a template's
//!   behalf. Nothing is written when an actor leaves or a runtime stops, so
//!   nothing depends on a graceful exit. Usage stays where it is measured, on
//!   each response's [`ResponseMeta`], and a session's duration is the span
//!   of its posts.
//! - **Note.** How a model reads a join, one convention for every provider
//!   ([`ThreadRecords::note`]):
//!   `<system>Coach joined at 2026-11-22T09:10Z, 2 days 3 hours after the last post.</system>`.
//!   The gap is measured from the last post that is not a log, and omitted
//!   when there is none or it is under a minute. Consecutive notes, joins,
//!   edits and deletions alike, are one message, a line each inside one
//!   `<system>`. A note is sent in the user
//!   role whoever joined, the reading agent's own join included
//!   ([`ModelPost::Note`]): it is something that happened, never something
//!   the agent said. An edit, a deletion and a compaction are read as notes
//!   too (Posts); no other log reaches a model. An interrupted text is read
//!   whole, as it was written, followed by its own note
//!   ([`ThreadRecords::interruption_note`]),
//!   `<system>Coach was interrupted partway through that post.</system>`,
//!   saying nothing of how much of it landed, which the reader judges. An
//!   empty one is read as its note alone,
//!   `<system>Coach was interrupted before saying anything.</system>`.
//!
//! # Posting and turns
//!
//! The records are the bus. Any actor present may post at any time, and
//! posting never requires holding a turn: a composer appends its post the
//! moment it is submitted.
//!
//! - **Last word.** The newest post that is neither a log nor a
//!   [`ToolOutput`] closing an interrupted call, which nobody said
//!   ([`ThreadRecords::last_word`]). A tree tests it with
//!   [`<LastWord/>`](crate::prelude::LastWord).
//! - **Turn.** An action. A thread's behavior decides when each actor's
//!   action runs, and that is the whole of turn taking; a thread with no
//!   behavior takes posts from whoever is present. A person's turn
//!   ([`UserInput`](crate::prelude::UserInput)) is a wait on the records: on
//!   an actor it passes once the last word is theirs and complete, and on an
//!   entity that is no actor once any person's words are unread.
//! - **Open turn.** An agent's turn from its model call to its last tool's
//!   answer, waiting on a permission included
//!   ([`ThreadWindows::turn_open`]).
//! - **Unread.** A person's words no agent has read, by the
//!   [`ResponseMeta`]'s `read` of the agents' own posts, so words landing
//!   while an agent writes are unread though its post ends after them
//!   ([`ThreadRecords::unread_word`]).
//! - **Owed turn.** One the runtime stopped in the middle of, a tool's
//!   answer or a call without one its agent's last word. Joining the thread
//!   again closes the call, its output saying it may or may not have run,
//!   and the turn is owed ([`OwedTurn`](crate::prelude::OwedTurn)): a
//!   person's turn passes and `<LastWord/>` fails for that agent, until any
//!   turn begins.
//! - **Interrupt.** A running turn cut short ([`InterruptTurn`](crate::prelude::InterruptTurn)), beet's own
//!   and the same for every provider, since no request API takes input
//!   during a response: the model's stream is dropped, the post in progress
//!   closed as interrupted, the turn's tool calls cancelled, each given an
//!   output saying so, and the turn passes. A turn cut short before anyone
//!   said a word since it began is recorded as an empty interrupted text,
//!   its actor's word, so the turn it answered waits for a new post rather
//!   than being answered again. [`InterruptOnPost`](crate::prelude::InterruptOnPost) on an agent is
//!   that agent's manners: any post by another actor that is not a log
//!   interrupts it, so a join interrupts nobody.
//!
//! A model reads its context in model order ([`ThreadRecords::model_posts`]):
//! a [`ToolCall`] is followed at once by the [`ToolOutput`] whose subject it is,
//! and a post landing between them is read after the output, so a post made
//! mid tool call never breaks a provider's pairing of the two.
//!
//! A thread has one of three **shapes**, each the shape of its behavior and
//! its actors, never a mode of the thread, and each independent of whether an
//! actor speaks or types:
//!
//! - **Turn based.** A `Sequence` of actors, one acting at a time. A post made
//!   while an agent works stops nothing and is not lost: every model call
//!   reads the agent's whole context, so the agent reads it at its next
//!   call, ie between two tool calls of the same turn.
//! - **Semi duplex.** Turn based with interrupts: its agents carry
//!   `InterruptOnPost`, so a post, or the composer's stop control, cuts the
//!   running turn and the `Sequence` moves on, answering the person now. It
//!   is the same `Sequence`, since a person's turn already passes when the
//!   last word is theirs.
//! - **Full duplex.** Actors under a `Parallel` act at once and may speak over
//!   each other. Nothing interrupts anybody on another's behalf: whether an
//!   actor yields when another speaks is its own `InterruptOnPost`.
//!
//! # Editing and deleting
//!
//! Only its author may edit or delete a post, and only a completed post of text
//! or attachments of the thread itself, never one a branch inherits
//! ([`LoadedPost::check_change`]). An edit ([`EditPost`]) replaces the post's content
//! and appends a [`PostEdited`] holding the original. A
//! deletion ([`DeletePost`]) is a tombstone: the post's status becomes
//! `deleted` and its body stays, with a [`PostDeleted`] saying when
//! ([`PostDeleted`]). The log and the post are one atomic batch, or where
//! the store has none the log is written first. The post is replaced under the
//! cid its window read it at, so a conflicting change is refused to whoever
//! made it, never retried over another's. Window sync carries the change to
//! every window of the runtime that loaded the post, and only the window
//! making it writes it. Nothing is scrubbed, and a post changed twice has
//! two logs, so its history reads by `post_by_subject`.
//!
//! # Everything and shown
//!
//! The store and a window's records hold everything ([`ThreadStore::posts`],
//! [`ThreadRecords::posts`]). **Shown** is a thread without what was edited
//! away or deleted: [`ShownPosts`], derived from the records in memory and
//! stored nowhere, the same posts with a deleted post's body, an edit's
//! original and a compaction that may no longer be read each emptied. A
//! deleted post stays in it, so a view can say it was there, and
//! [`AgentPost`] reads it as deleted and nothing else. It is the whole list
//! as one immutable type, made in one place ([`ThreadRecords::shown`]), so a
//! list in hand is known clean and no reader judges a post at a time; a post
//! nobody touched is the records' own, shared rather than copied.
//!
//! | reader | reads |
//! | --- | --- |
//! | a view, a composer, a browser tab, a `ThreadRoute` answer | shown |
//! | an agent in the conversation, its context and its tools | shown |
//! | a compaction thread, its message and its `<ReadPosts/>` | everything |
//! | `ServeTables`, a program asking for a thread's rows | everything |
//!
//! Who reads what is decided by where a reader sits, never by a flag an
//! author could set.
//!
//! # Contexts and compaction
//!
//! - **Context.** What one model call reads ([`ThreadRecords::model_posts`]):
//!   the seed unless a compaction holds it, the reading agent's newest
//!   compaction as a note ([`ThreadRecords::compaction_note`]), then every
//!   shown post after that compaction's subject, with the notes among them.
//!   With no compaction it is the whole shown thread. Its size is the last
//!   response's recorded input, plus the estimate of what followed what that
//!   response read ([`ThreadRecords::context_tokens`]), the one estimate a
//!   quarter of a post's length as json and a thousand a file
//!   ([`ThreadRecords::estimate`]).
//! - **Chaining.** A request continuing a provider's stored response sends
//!   only what follows the newest post that response read (its
//!   [`ResponseMeta`]'s `read`), never chaining to one whose `read` covers a
//!   post changed since ([`ThreadRecords::stored_response`]), but to the
//!   newest that does not, else sending everything; a compaction starts a
//!   new chain, so no response older than the agent's newest is chained to.
//! - **Compaction.** A stored summary of everything up to one post, a
//!   [`Compaction`] post authored by the agent whose context it is
//!   ([`Compaction`]: its text, the first post it was given verbatim, the
//!   compaction it folds in and whether the seed is inside). It is opt in,
//!   on the agent ([`Compact`](crate::prelude::Compact)`{template, at, keep, step, method, seed, backfill}`),
//!   and done by another: a thread of its own, built from the named template
//!   for one compaction, run as a function and despawned, its model named
//!   there and never assumed to be the conversation's. It is told the newest
//!   summary, what changed under it and what to fold in, may read the
//!   thread's posts through its one tool
//!   ([`<ReadPosts/>`](crate::prelude::ReadPosts)), is seeded with the rule
//!   ([`<CompactInstructions/>`](crate::prelude::CompactInstructions)), and
//!   answers the new summary. It runs inside the agent's turn, before a model
//!   call, so an interrupt drops it and leaves the older one in force. Every
//!   post is summarised or read verbatim, with no gap: each compaction is
//!   given the posts after the last one's subject, and the boundary never
//!   falls between a call and its output or on a post in progress.
//! - **Stale.** A compaction covering a post edited or deleted after its
//!   message was built ([`ThreadRecords::is_stale`]). Only an agent's newest
//!   compaction is read ([`ThreadRecords::compaction`]), and never a stale
//!   one: it is refreshed before the agent's next model call, one call however
//!   many changed, and a refresh that fails ends the turn on its error.
//!
//! What was edited away or deleted is sensitive: a compaction thread reads
//! it, to know what to take out, and a summary holds none of it. People see
//! the original posts wherever nobody edited or deleted them, and a view
//! shows a compaction as a divider saying how far it covers, never its text.
//!
//! # Tools
//!
//! - **Tool.** A route of an agent's own `<Router>`, its identity its route
//!   path, so a call of anything else is that router's not-found. A route of
//!   the surrounding url space becomes a tool through
//!   [`<RouteTool/>`](crate::prelude::RouteTool).
//!
//! # Choices
//!
//! - **Choice.** A question put to the actors of a thread with the options
//!   it allows ([`Choice`]), a log, so it neither takes the last word nor
//!   reaches a model. Whoever put it waits for its answer, a
//!   [`Chosen`] log naming one option, which any window may post and whose
//!   first stands ([`ThreadRecords::chosen`]). An agent puts one through
//!   its [`{AskChoice}`](crate::prelude::AskChoice) tool.
//! - **Permission.** A choice about a tool call, its subject the call, each
//!   option a [`Consent`] ([`AskPermission`](crate::prelude::AskPermission)):
//!   allowed the call runs, rejected its output says so, and a consent
//!   given always answers every later call of the tool in the thread. It
//!   shows what the tool's route says the call is about
//!   ([`PermissionDetails`](crate::prelude::PermissionDetails)), and one
//!   nobody answers in ten minutes, by default, is refused.
//! - **Asked each time.** A permission offering no consent for a later call
//!   and heeding none given: one declared so, `AskPermission{each_time:true}`,
//!   and any in a thread holding a post of another origin, where a
//!   stranger's words may be what the agent acts on next.
//!
//! # Lineage
//!
//! Two relations between threads live on the [`Thread`], each naming a
//! post by the path of its document in the package
//! ([`Thread::post_path`]) and each set by an entry param:
//!
//! - **Spawned** (`--spawned-by`): started by the action of a post in another
//!   thread, ie a delegate call, a loop's decision or an actor opening a
//!   sub-thread from a post. Causal only, no context comes with it.
//! - **Branch** (`--branch-of`): a thread continuing another's history up to
//!   a post, then going its own way, reading its ancestors' partitions rather
//!   than copying them. A branch lives in its parent's store, so
//!   `--branch-of` naming a post the mount's store does not list is refused,
//!   as is `--branch-of` beside `--thread`. It opens with its parent's posts,
//!   so creating a branch reads no seed, and its seed is its lineage root's.
//!   A tool call answered only after the branch point is closed in the
//!   branch with an output of its own, saying the answer is not known there.
//!
//! # Limits
//!
//! Recorded here and built by nothing:
//!
//! - every surface of a template is the same User actor, since people have no
//!   identity yet, and an [`EntryPosts`] author is who its maker says;
//! - no route lists the threads of a store;
//! - window sync is one runtime's, so windows in two runtimes see each other's
//!   posts, and an edit, only on entering, and a backend's own change feed is
//!   unused;
//! - an actor's leaving is not recorded: presence is a status nothing keeps;
//! - a held thread's behavior starts again from its top, its agents joining
//!   again, since a behavior's position, whose turn it is, is never stored;
//! - nothing erases for good, a deletion being a tombstone, and what another
//!   post repeats of a deleted one stays, an agent's own reply included,
//!   until its author removes it;
//! - the posts of one origin are taken once by one runtime, so two bringing
//!   them to one thread at the same moment may both post them;
//! - an agent holding a tool over the blob store a `JsonTableStore` sits in,
//!   or one reaching `ServeTables`, reads the rows themselves, so such a
//!   thread is declared over a folder of its own;
//! - a summary leaves out what was deleted because its model is told to,
//!   which nothing can prove;
//! - a `JsonTableStore` rewrites its partition on each write, and a browser's
//!   local storage holds about 5 MB in all.
mod actor;
mod authored_actor;
pub use authored_actor::*;
mod record_id;
pub use record_id::*;
mod load_thread;
pub use load_thread::*;
#[cfg(feature = "action")]
mod route_post;
#[cfg(feature = "action")]
pub use route_post::*;
mod seed;
pub(crate) use seed::*;
mod thread;
mod thread_documents;
pub use thread_documents::Participant;
pub use thread_documents::Participants;
pub(crate) use thread_documents::*;
mod thread_query;
mod thread_records;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod thread_scale;
mod thread_store;
pub use thread_store::Reach;
pub use thread_store::SyncedRecords;
#[cfg(feature = "action")]
pub(crate) use thread_store::ThreadFlush;
pub use thread_store::ThreadStore;
pub(crate) use thread_store::sync_records_to_store;
mod agent_post;
pub use agent_post::*;
mod post;
mod post_content;
pub use post_content::*;
mod post_file;
pub use post_file::*;
mod choice;
pub use choice::*;
mod model_text;
mod post_log;
pub(crate) use model_text::ModelText;
mod session;
mod window;
pub use actor::*;
pub use post::*;
pub use post_log::*;
pub use session::*;
pub use thread::*;
pub use thread_query::*;
pub use thread_records::*;
pub use window::*;
mod response_meta;
pub use response_meta::*;
mod post_replay;
pub use post_replay::PostReplay;
mod compaction;
pub use compaction::Compaction;
mod shown_posts;
pub use shown_posts::ShownPosts;
mod edit_post;
pub use edit_post::*;
mod entry_posts;
pub use entry_posts::EntryPosts;
#[cfg(feature = "action")]
pub(crate) use entry_posts::FoundOrigins;
#[cfg(feature = "action")]
mod owed_turn;
#[cfg(feature = "action")]
pub use owed_turn::OwedTurn;
#[cfg(feature = "action")]
pub(crate) use owed_turn::Unanswered;
mod revision;
pub use revision::PostRevision;
pub use revision::Revision;
pub(crate) use revision::RevisionLog;
mod keep_blobs;
pub use keep_blobs::KeepBlobs;
pub(crate) use keep_blobs::release_bytes;
