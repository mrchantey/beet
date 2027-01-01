# Starters

Small packages to begin from, and a page anybody can have one of their own from without a terminal.

- `shared-list/`: who does what by when, anybody in it changing any of it
- `sign-up-sheet/`: slots whoever runs it writes, each filled by anybody in it
- `notice-board/`: posts, each its author's
- `roster/`: a row a day, written by whoever runs it
- `poll/`: one question, and the answers of whoever is in it

Each is a whole package in a folder, an entry saying what it keeps and who may change it, and one page. Whoever a package belongs to is its admin and says who is in it from the page itself.

## Offer them

```sh
just build-starters
beet --entry=examples/starters
```

A person opens the page, signs in and picks one, and theirs is served from then on at an address of its own, belonging to the account they signed in with. `main.bsx` says who may make one, anybody with an account as it is written: grant `members` instead, beside a list of them, to choose who.

`<CopyServer/>` does the serving, and its docs say what it takes and what a copy shares with the runtime offering it. Each copy has a port of its own on this machine, so for now whoever uses one does so from the machine it runs on. What is kept in a copy is in `.records/copies/`, which removing it from the page leaves where it is.

## Change one

Take its folder. Run alone it belongs to no account until its entry names one, whose admin is then the person signing in to it:

```bsx
<AtprotoAccount bx:ref="owner" {AtprotoIdentity{handle:"beetmania.beet.org", did:"did:plc:.."}}/>
<CallOnReady {(HttpServer{port:8080}, DomServer, SweepDescendants, AccountRef($entity:owner))}>
```

`tests/starters.rs` picks one in a browser: a person has a list of their own running, lets somebody in, and finds it where it was once its host starts again.
