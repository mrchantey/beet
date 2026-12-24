//! The world bridge: how a sandboxed [`Script`](crate::prelude::Script) reaches
//! the [`World`](bevy::prelude::World) without holding any authority over it.
//!
//! A script's `world` global is a channel, not the world: every method on it is
//! a *request*: the script sends a [`WorldCall`] and awaits a promise, the host
//! performs the operation against the live world and answers with a
//! [`WorldReply`], and that reply settles the promise.
//!
//! So world access is served live rather than mediated in phases. A read
//! returns the world as it is at the moment of the call, a write lands
//! immediately and in order, a `spawn` resolves to a real entity id the next
//! line can use, and a refused call rejects where it was made, catchable by the
//! script. What the script never holds is the world itself: it holds a channel,
//! and the host decides what crosses it.
//!
//! Every backend serves through one [`WorldBridge`], and every operation is
//! async: it takes exclusive world access for as long as it needs and gives it
//! back, so a check that is legitimately asynchronous runs with nothing held.
//! [`WorldRead`] and [`WorldWrite`] are the synchronous `&mut World` halves
//! those sections call.
//!
//! ## Reach
//!
//! A world-capable script may address any component by default. A scene running
//! a script it trusts less narrows its [`ScriptConfig`], and the bridge, not the
//! script, enforces it per call: reads check the read filter, mutations check
//! the write filter, and a small set of components (the config itself and the
//! script carriers) is refused unconditionally, so a script can never widen its
//! own grant. Withholding the world entirely is the same config's `world: false`,
//! which leaves no `world` global to reach for at all.
//!
//! ## Documents
//!
//! `world.get_field`/`world.set_field` (and the `world.entity(id)` forms) address
//! a *document field* rather than a component, resolving the way a widget's
//! binding does: the subject entity's nearest ancestor
//! [`Record`](beet_core::prelude::Record), prefixed by any
//! [`FieldScope`](beet_core::prelude::FieldScope) between them. So a
//! `bx:event:<event>` script writes the field its own markup names without ever naming
//! a document, and the change fans out to every widget bound to it. Reach is
//! checked against `Record` itself, so a config narrowing components narrows
//! the helpers with it.
//!
//! `with_field(path, func)` is the pair composed: read, apply `func`, write
//! back. It lives in the shim rather than as a host operation because a closure
//! has no wire form, which also means it is *not* one exclusive section: the
//! read and the write are two calls with the ordinary window between them (the
//! one [`WorldOp`]'s schema check documents). A script's own calls stay ordered,
//! so that is invisible within one run; two scripts racing the same field would
//! lose an update, and the answer there is a narrower named operation, not a
//! closure.
//!
//! `unset_field(path)` puts back what the record's default holds, so nothing
//! is stored there.
//!
//! ## The user's own fields
//!
//! `target.user("Theme")` answers the same four verbs over what the user set
//! of the nearest component of a type
//! ([`EditUserField`](beet_core::prelude::EditUserField)), where `get` reads
//! what the component holds, whoever set it: a page its author made dark
//! answers `undefined` for `target.user("Theme").get_field("scheme")` until
//! its user chooses. Reach is checked against the component itself, so a
//! script granted `Record` alone recolors nothing.
//!
//! ```js
//! const theme = target.user("Theme");
//! await theme.set_field("scheme", "Dark");
//! await theme.unset_field("scheme");
//! ```
//!
//! ## Records
//!
//! A record's verbs are the field helpers' siblings:
//! `target.create_record(collection, value, key)` creates a record of a
//! collection the subject's package declares, under `key` where given and
//! never over one held, `target.delete_record()` deletes the named record the
//! subject is bound to, a listed row's for a button inside it, and the
//! recovery pair answers a record that failed to read:
//! `target.reset_record()` removes what is stored so it reads its default
//! again, and `await target.export_record()` answers its stored row as
//! written with its failure, `{ row, failure }`. Each triggers its event
//! ([`CreateRecord`](beet_core::prelude::CreateRecord),
//! [`DeleteRecord`](beet_core::prelude::DeleteRecord),
//! [`ResetRecord`](beet_core::prelude::ResetRecord),
//! [`ExportRecord`](beet_core::prelude::ExportRecord)) for the runtime keeping
//! the package's records, checked against `Record` as the field helpers are.
//! A listed row's verbs act on the row the subject is in, or the row its
//! editor binds: `target.open_record()` opens it in every editor bound to
//! its list ([`OpenRecord`](beet_core::prelude::OpenRecord)),
//! `target.rename_record(key)` moves a record of the user's to a new key
//! ([`RenameRecord`](beet_core::prelude::RenameRecord)),
//! `target.save_record_as(key)` saves its value as a new record of the list's
//! collection ([`SaveRecordAs`](beet_core::prelude::SaveRecordAs)), each
//! verb naming no key taking the text of its list's name field
//! ([`RecordNameField`](beet_core::prelude::RecordNameField)) where it holds
//! one, and
//! `target.revert_record()` removes the user's patch over a file
//! ([`RevertRecord`](beet_core::prelude::RevertRecord)), which
//! `target.commit_record()` writes into the package's file instead, its
//! author's ([`CommitRecord`](beet_core::prelude::CommitRecord)), and
//! `target.commit_record(name)` writes the open value as a new file of the
//! list's folder, a preset.
//! A draft's pair takes any subject beneath a `Draft`:
//! `target.save_draft()` writes every record it holds to its owner's layer
//! ([`SaveDraft`](beet_core::prelude::SaveDraft)), and
//! `target.discard_draft()` drops them with nothing written
//! ([`DiscardDraft`](beet_core::prelude::DiscardDraft)).
//! A params-bound record answers its share link to
//! `await target.share_url()`, its changes from the defaults every recipient
//! holds with the selection dropped, rejected while too long to share
//! ([`ShareUrl`](beet_core::prelude::ShareUrl)).
//! The user's space's pair takes any subject under the package:
//! `await target.reset_space()` discards everything the user's space on this
//! device holds for it ([`ResetSpace`](beet_core::prelude::ResetSpace)), and
//! `await target.sync_space()` syncs it with the tables the package designates
//! ([`SyncSpace`](beet_core::prelude::SyncSpace)), each refusal rejecting the
//! call for the page to show where it asked. `await target.sign_in(account)`
//! signs the user in to their own atproto account and
//! `await target.sign_out()` out of it ([`SignIn`](beet_core::prelude::SignIn),
//! [`SignOut`](beet_core::prelude::SignOut)), a refusal rejecting the same way.
//!
//! ## Vocabulary
//!
//! [`DynamicComponent`](beet_core::prelude::DynamicComponent) mints a component
//! type with no rust definition behind it, holding a [`Value`](beet_core::prelude::Value), so a scene can add words
//! the engine never shipped and a script can read and write them exactly as it
//! does a registered one. Its
//! [`ValueSchema`](beet_core::prelude::ValueSchema) is what the word *means*:
//! open by default, and once declared, every write is validated against it
//! before the value reaches the component's storage, so a rejection reaches the
//! script as the same catchable error a refusal is.

// the wire form of an entity, one pair of helpers so the format lives in one
// place.
pub mod entity_id;

mod world_bridge;
mod world_call;
mod world_read;
mod world_write;
pub use world_bridge::*;
pub use world_call::*;
pub use world_read::*;
pub use world_write::*;

// The JS half is only meaningful where something evaluates it, and both the
// embedded engine and the browser's host-realm runner splice it, so it lives
// beside the data types and stays crate-internal.
#[cfg(any(feature = "quickjs", all(feature = "std", target_arch = "wasm32")))]
mod world_shim;
#[cfg(any(
	feature = "quickjs",
	all(feature = "std", target_arch = "wasm32")
))]
pub(crate) use world_shim::WORLD_SHIM;

#[cfg(test)]
pub(crate) mod test_ext;
