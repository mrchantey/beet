//! Seeds through a [`BlobStore`], validated as they are read.
use crate::prelude::*;
use beet_core::prelude::*;

impl BlobStore {
	/// Read the [`SeedDocument`] at `path`, validating it against its own
	/// schema exactly as [`SeedDocument::read`] does and naming `path` on
	/// failure.
	pub async fn get_document(
		&self,
		resolver: SchemaResolver<'_>,
		path: &FwdPath,
	) -> Result<SeedDocument> {
		let bytes =
			MediaBytes::new(document_media_type(path), self.get(path).await?);
		SeedDocument::read(resolver, path.as_str(), &bytes).await
	}

	/// Write `document` to `path`, in the byte-deterministic form a reopen
	/// re-saves identically.
	pub async fn insert_document(
		&self,
		path: &FwdPath,
		document: &SeedDocument,
	) -> Result {
		let (_, bytes) = document.to_bytes(document_media_type(path))?.take();
		self.insert(path, bytes).await
	}
}

/// The format a document at `path` is stored in: the one its extension names,
/// json for a path naming none.
pub(crate) fn document_media_type(path: &FwdPath) -> MediaType {
	path.media_type().unwrap_or(MediaType::Json)
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// `{ label: String }`.
	fn todo_schema() -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			name: Some("TodoItem".into()),
			description: None,
			allow_additional: false,
			fields: vec![NamedFieldSchema::new(
				"label",
				ValueSchema::String(default()),
			)],
		})
	}

	/// A seed reads back as it was written, and one its schema refuses fails
	/// the read, naming the file and the field.
	#[beet_core::test]
	async fn a_seed_round_trips_through_a_store() {
		let store = BlobStore::temp();
		let read = async || {
			store
				.get_document(
					SchemaResolver::default(),
					&fwd_path!("todo.json"),
				)
				.await
		};
		let seed =
			SeedDocument::new(todo_schema(), value!({ "label": "buy milk" }));
		store
			.insert_document(&fwd_path!("todo.json"), &seed)
			.await
			.unwrap();
		read().await.unwrap().xpect_eq(seed);

		let refused = SeedDocument::new(todo_schema(), value!({}));
		store
			.insert_document(&fwd_path!("todo.json"), &refused)
			.await
			.unwrap();
		read()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("todo.json")
			.xpect_contains("label");
	}
}
