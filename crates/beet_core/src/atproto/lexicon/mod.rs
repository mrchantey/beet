//! Lexicons, atproto's documents of shapes, generated from the types they
//! describe so a stranger reads beet's records by the `$type` each carries.
//!
//! - [`LexiconDoc`], one lexicon as a `com.atproto.lexicon.schema` record
//!   publishes it, its defs each a [`LexiconSchema`], what the language has
//!   no word for beside it as a [`LexiconShape`], and its record read back as
//!   fields ([`LexiconDoc::record_schema`])
//! - [`LexiconSet`], lexicons generated from [`ValueSchema`]s, a record
//!   collection's from its [`LexiconRecord`], moved under another authority
//!   for a rehearsal, and the validator checking a value against one
//!
//! What may change between two of them is asked of the fields each reads
//! back as ([`LexiconDoc::broken_by`]), by the rule a package's own releases
//! keep ([`ValueSchema::record_breaks_from`]).
//!
//! A lexicon resolves by its authority: `org.beet.scene`'s is `beet.org`,
//! whose `_lexicon.beet.org` TXT record names the account publishing it
//! ([`Nsid::lexicon_record`]), never a parent domain's.
mod lexicon_doc;
mod lexicon_lowering;
mod lexicon_reading;
mod lexicon_set;
mod lexicon_shape;
mod lexicon_validate;
pub use lexicon_doc::*;
pub use lexicon_set::*;
pub use lexicon_shape::*;
