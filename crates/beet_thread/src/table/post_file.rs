//! The files a post holds by reference, see [`PostFile`].
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::exports::bytes::Bytes;

/// A file a post holds by reference, one of its [`Attachments`], ie one of
/// the files a tool answered ([`AgentPost::new_function_call_output_files`]),
/// named by its post and its index there. Its bytes live at
/// `blobs/<thread>/<cid>` in the nearest blob store, or in memory on the post until they are written
/// (the model page, [`crate::table`], "Bytes").
#[derive(Debug, Clone, PartialEq)]
pub struct PostFile {
	/// The thread the post is of.
	thread: ThreadId,
	/// The post holding the file.
	post: PostId,
	/// Where the file is among its post's files.
	index: usize,
	/// The reference to the file's bytes.
	blob: BlobRef,
	/// The file's name without its extension.
	file_stem: Option<SmolStr>,
}

/// A file by its post and its index there ([`PostFile::key`]).
pub type FileKey = (PostId, usize);

impl PostFile {
	/// The files `post` holds, in order: those of its [`Attachments`].
	pub fn of(post: &LoadedPost) -> Vec<Self> {
		post.body()
			.get(Attachments::DEF.as_str())
			.ok()
			.and_then(|files| files.clone().into_serde::<Attachments>().ok())
			.unwrap_or_default()
			.files
			.into_iter()
			.enumerate()
			.map(|(index, AttachedFile { blob, file_stem })| Self {
				thread: post.thread(),
				post: post.id(),
				index,
				blob,
				file_stem,
			})
			.collect()
	}

	/// The newest `keep` of `files`, given oldest first: the ones a context
	/// keeping `keep` carries ([`KeepBlobs`]).
	pub fn newest(
		files: impl DoubleEndedIterator<Item = Self>,
		keep: usize,
	) -> HashSet<FileKey> {
		files.rev().take(keep).map(|file| file.key()).collect()
	}

	/// The thread the post holding the file is of.
	pub fn thread(&self) -> ThreadId { self.thread }
	/// The post holding the file.
	pub fn post(&self) -> PostId { self.post }
	/// Where the file is among its post's files.
	pub fn index(&self) -> usize { self.index }
	/// The file by its post and index.
	pub fn key(&self) -> FileKey { (self.post, self.index) }
	/// The reference to the file's bytes.
	pub fn blob(&self) -> &BlobRef { &self.blob }
	pub fn media_type(&self) -> MediaType { self.blob.mime_type.clone() }
	/// The file's length in bytes.
	pub fn size(&self) -> u64 { self.blob.size }
	pub fn file_stem(&self) -> Option<&str> { self.file_stem.as_deref() }

	/// The stem and the media type's extension.
	pub fn filename(&self) -> String {
		Self::filename_of(self.file_stem(), &self.blob.mime_type)
	}

	/// A filename of `file_stem`, by default `file`, and the extension of
	/// `media_type`.
	pub fn filename_of(
		file_stem: Option<&str>,
		media_type: &MediaType,
	) -> String {
		let file_stem = file_stem.unwrap_or("file");
		match media_type.extension() {
			Some(ext) => format!("{file_stem}.{ext}"),
			None => file_stem.to_string(),
		}
	}

	/// The one line naming this file, what a reader that cannot carry it
	/// reads, ie `[file: report.pdf, application/pdf, 12 KB]`.
	pub fn line(&self) -> String {
		let size = match self.size() {
			size if size < 1024 => format!("{size} B"),
			size if size < 1024 * 1024 => format!("{} KB", size / 1024),
			size => format!("{} MB", size / (1024 * 1024)),
		};
		format!(
			"[file: {}, {}, {size}]",
			self.filename(),
			self.blob.mime_type
		)
	}

	/// The line of a file a context lists rather than carries
	/// ([`KeepBlobs`]), naming it by its post and its index there, counted
	/// from one, ie `[file: cat.png, image/png, 3 KB] file 2 in post 3mwj..`.
	pub fn listing(&self) -> String {
		format!(
			"{} file {} in post {}",
			self.line(),
			self.index + 1,
			self.post
		)
	}
}

impl LoadedPost {
	/// The files this post holds by reference, in order ([`PostFile`]).
	pub fn files(&self) -> Vec<PostFile> { PostFile::of(self) }

	/// This post holding `files`, each a [`MediaBytes`] and its stem, as its
	/// [`Attachments`], the bytes held in memory until they are written to
	/// the blob store. None leaves it as it was.
	pub(crate) fn with_files(
		mut self,
		files: impl IntoIterator<Item = (MediaBytes, Option<String>)>,
	) -> Self {
		let (files, bytes): (Vec<AttachedFile>, Vec<Bytes>) = files
			.into_iter()
			.map(|(media, file_stem)| {
				let (media_type, bytes) = media.take();
				let attachment = AttachedFile {
					blob: BlobRef::of(&bytes, media_type),
					file_stem: file_stem.map(SmolStr::from),
				};
				(attachment, bytes)
			})
			.unzip();
		// references to blobs always serialize
		if !files.is_empty()
			&& let Ok(files) = Value::from_serde(&Attachments { files })
		{
			self.body_mut().insert(Attachments::DEF.as_str(), files);
			self.set_bytes(bytes);
		}
		self
	}
}
