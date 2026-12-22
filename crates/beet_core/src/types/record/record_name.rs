//! [`RecordNameField`]: the text naming what its list's next verb makes.
use crate::prelude::*;

/// Marks the field whose text names what the list it is bound to makes next,
/// its [`Value`] the text: a [`CreateRecord`] or [`SaveRecordAs`] naming no
/// key takes it as the new record's, a [`RenameRecord`] naming none as the
/// record's new key, and a [`CommitRecord`] naming no file as the new file's
/// name. A verb taking it empties it once it lands, and an empty field names
/// nothing, so a create mints its key and a commit writes the open file. How a
/// page asks its user for a name with no browser `prompt`: bound to its list
/// as an editor is, by a [`RecordRef`] above it, or by sitting beneath it.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct RecordNameField;
