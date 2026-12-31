use crate::o11s::Annotation;
use crate::o11s::ContentPart;
use crate::o11s::OutputContent;
use crate::prelude::*;
use beet_core::prelude::*;

#[derive(Debug, Default)]
pub struct PostPartialMap {
	annotation_inliner: AnnotationInliner,
	/// Map partial item keys to the created [`PostId`]
	post_key_map: HashMap<PostPartialKey, PostId>,
}

impl PostPartialMap {
	pub fn new() -> Self { Self::default() }

	pub fn with_annotation_inliner(
		mut self,
		inliner: AnnotationInliner,
	) -> Self {
		self.annotation_inliner = inliner;
		self
	}

	/// Apply a stream of partial items against the post map, producing
	/// [`PostChanges`] describing what was created or modified.
	/// Also registers call_id and response_item mappings for new posts.
	///
	/// A finished post never changes, since its store writes it once: a
	/// partial naming one again is dropped, ie the whole response some
	/// providers end on. A mapper finishes a post only by what is last to
	/// change it.
	pub fn apply_posts(
		&mut self,
		posts: &mut HashMap<PostId, LoadedPost>,
		author: &ActorId,
		thread: ThreadId,
		partial_items: impl IntoIterator<Item = PostPartial>,
	) -> Result<PostChanges> {
		let mut changes = PostChanges::default();
		for partial_item in partial_items {
			let PostPartial {
				key,
				status,
				content,
			} = partial_item;
			if let Some(&post_id) = self.post_key_map.get(&key) {
				let post = posts.get_mut(&post_id).ok_or_else(|| {
					bevyhow!("no post {post_id} for the response item {key:?}")
				})?;
				if !post.in_progress() {
					continue;
				}
				let before = post.clone();
				post.set_status(status);
				self.apply_partial_content(&key, content, post)?;
				if *post != before {
					// one made by these same partials is created as it now is
					match changes
						.created
						.iter_mut()
						.find(|created| created.id() == post_id)
					{
						Some(created) => *created = post.clone(),
						None => changes.modified.push(post.clone()),
					}
				}
			} else {
				// create new post
				let post = self.partial_content_into_post(
					posts,
					&key,
					content,
					author.clone(),
					thread,
					status,
				)?;
				let post_id = post.id();

				// register response key -> post id
				self.set_post_key(key, post_id)?;

				changes.created.push(post.clone());
				posts.insert(post_id, post);
			}
		}
		changes.xok()
	}

	// ═══════════════════════════════════════════════════════════════════════
	// Response item key mapping
	// ═══════════════════════════════════════════════════════════════════════

	fn set_post_key(&mut self, key: PostPartialKey, post_id: PostId) -> Result {
		if self.post_key_map.contains_key(&key) {
			bevybail!("post_key_map already has an entry for key {key:?}");
		} else {
			self.post_key_map.insert(key, post_id);
		}
		Ok(())
	}

	fn get_response_item(&self, key: &PostPartialKey) -> Result<PostId> {
		self.post_key_map.get(key).cloned().ok_or_else(|| {
			bevyhow!("no post_id registered for responses item key {key:?}")
		})
	}
	// Annotation helpers
	// ═══════════════════════════════════════════════════════════════════════

	fn inline_output_text_annotations(
		&self,
		text: &str,
		annotations: &[Annotation],
	) -> String {
		self.annotation_inliner
			.inline_annotations(text, annotations)
	}

	// ═══════════════════════════════════════════════════════════════════════
	// Post creation from partial content
	// ═══════════════════════════════════════════════════════════════════════

	/// Convert a [`PartialContent`] into a new [`Post`], inlining
	/// annotations as markdown where appropriate.
	/// The key is used to disambiguate content types for generic variants
	/// like [`PartialContent::Delta`].
	fn partial_content_into_post(
		&self,
		posts: &mut HashMap<PostId, LoadedPost>,
		key: &PostPartialKey,
		partial: PartialContent,
		author: ActorId,
		thread: ThreadId,
		status: PostStatus,
	) -> Result<LoadedPost> {
		match partial {
			PartialContent::OutputContent(OutputContent::OutputText(t)) => {
				let text = if t.annotations.is_empty() {
					t.text
				} else {
					self.inline_output_text_annotations(
						&t.text,
						&t.annotations,
					)
				};
				AgentPost::new_text(author, thread, text, status)
			}
			PartialContent::OutputContent(OutputContent::Refusal(r)) => {
				AgentPost::new_refusal(author, thread, r.refusal, status)
			}
			PartialContent::ContentPart(ContentPart::InputText(t)) => {
				AgentPost::new_text(author, thread, t.text, status)
			}
			PartialContent::ContentPart(ContentPart::OutputText(t)) => {
				let text = if t.annotations.is_empty() {
					t.text
				} else {
					self.inline_output_text_annotations(
						&t.text,
						&t.annotations,
					)
				};
				AgentPost::new_text(author, thread, text, status)
			}
			PartialContent::ContentPart(ContentPart::Refusal(r)) => {
				AgentPost::new_refusal(author, thread, r.refusal, status)
			}
			PartialContent::ContentPart(ContentPart::ReasoningText(r)) => {
				AgentPost::new_reasoning(author, thread, r.text, status)
			}
			PartialContent::ContentPart(ContentPart::SummaryText(s)) => {
				AgentPost::new_reasoning_summary(
					author, thread, s.text, status,
				)
			}
			PartialContent::ContentPart(ContentPart::InputImage(img)) => {
				let media_type = MediaType::from_path(&img.image_url);
				AgentPost::new_link(
					author,
					thread,
					img.image_url,
					media_type,
					None,
					status,
				)
			}
			PartialContent::ContentPart(ContentPart::InputVideo(vid)) => {
				let media_type = MediaType::from_path(&vid.video_url);
				AgentPost::new_link(
					author,
					thread,
					vid.video_url,
					media_type,
					None,
					status,
				)
			}
			PartialContent::ContentPart(ContentPart::InputFile(file)) => {
				let media_type = file
					.filename
					.as_deref()
					.map(MediaType::from_path)
					.unwrap_or(MediaType::Bytes);
				let file_stem = file.filename.as_deref().and_then(|f| {
					std::path::Path::new(f)
						.file_stem()
						.and_then(|s| s.to_str())
						.map(|s| s.to_string())
				});
				if let Some(url) = file.file_url.clone() {
					AgentPost::new_link(
						author, thread, url, media_type, file_stem, status,
					)
				} else if let Some(data) = file.base64_data() {
					use base64::Engine;
					let bytes = base64::prelude::BASE64_STANDARD
						.decode(data)
						.map_err(|err| {
							bevyhow!(
								"Failed to decode base64 file data: {err}"
							)
						})?;
					AgentPost::new_attachment(
						author, thread, media_type, bytes, file_stem, status,
					)
				} else {
					bevybail!("InputFile has neither file_url nor file_data")
				}
			}
			PartialContent::FunctionCall {
				name,
				call_id,
				arguments,
			} => AgentPost::new_function_call(
				author, thread, name, call_id, arguments, status,
			),
			PartialContent::FunctionCallOutput { call_id, output } => {
				// the call this response made, the output's subject
				let call = posts
					.values()
					.find(|post| {
						post.is::<ToolCall>()
							&& post.field("call_id") == Some(call_id.as_str())
					})
					.map(LoadedPost::id)
					.ok_or_else(|| {
						bevyhow!(
							"an output for the call `{call_id}`, which this response did not make"
						)
					})?;
				AgentPost::new_function_call_output(
					author, thread, call, call_id, output, status,
				)
			}
			PartialContent::ReasoningContent { text, replay } => {
				let post =
					AgentPost::new_reasoning(author, thread, text, status);
				match replay {
					Some(replay) => post.with_replay(&replay)?,
					None => post,
				}
			}
			PartialContent::ModelChanged(change) => {
				LoadedPost::new_log(author, thread, &change)?
			}
			PartialContent::ReasoningSummary(text) => {
				AgentPost::new_reasoning_summary(author, thread, text, status)
			}
			PartialContent::Delta(delta) => {
				// During streaming, a delta may arrive before the post
				// is created (eg OutputTextDelta before OutputItemAdded
				// has content). Use the key to determine the post type.
				match key {
					PostPartialKey::ReasoningSummary { .. } => {
						AgentPost::new_reasoning_summary(
							author, thread, delta, status,
						)
					}
					PostPartialKey::Single { .. } => {
						// Single-key items are function calls; look up the
						// existing post to get the call_id.
						let post_id = self.get_response_item(key)?;
						let post = posts.get(&post_id).ok_or_else(|| {
							bevyhow!("no post {post_id} for the response item {key:?}")
						})?;
						let Some(AgentPost::FunctionCall(fc)) =
							post.as_agent_post()
						else {
							bevybail!("Expected FunctionCall post for key {key:?}")
						};
						AgentPost::new_function_call(
							author,
							thread,
							"",
							fc.call_id(),
							delta,
							status,
						)
					}
					PostPartialKey::Content { .. } => {
						// default to text for content-keyed deltas
						AgentPost::new_text(author, thread, delta, status)
					}
				}
			}
			PartialContent::TextDone { text, .. } => {
				AgentPost::new_text(author, thread, text, status)
			}
			PartialContent::RefusalDone { refusal } => {
				AgentPost::new_refusal(author, thread, refusal, status)
			}
			PartialContent::ReasoningDone { content } => {
				AgentPost::new_reasoning(author, thread, content, status)
			}
			PartialContent::AnnotationAdded { .. } => {
				bevybail!(
					"Cannot create post from an annotation event alone"
				)
			}
			PartialContent::FunctionCallArgumentsDone(_) => {
				bevybail!("Cannot create post from FunctionCallArgumentsDone without name and call_id context")
			}
		}
		.xok()
	}

	// ═══════════════════════════════════════════════════════════════════════
	// Mutation of existing posts from partial content
	// ═══════════════════════════════════════════════════════════════════════

	/// Apply a [`PartialContent`] to an existing [`Post`], mutating
	/// it in place. Handles deltas, replacements, and annotation inlining.
	fn apply_partial_content(
		&mut self,
		key: &PostPartialKey,
		partial: PartialContent,
		post: &mut LoadedPost,
	) -> Result {
		match partial {
			// ── OutputContent replaces matching post wholesale ───────
			PartialContent::OutputContent(OutputContent::OutputText(t)) => {
				let text = if t.annotations.is_empty() {
					t.text
				} else {
					self.inline_output_text_annotations(&t.text, &t.annotations)
				};
				post.set_text(text);
			}
			PartialContent::OutputContent(OutputContent::Refusal(r)) => {
				post.set_text(r.refusal);
			}

			// ── ContentPart replaces matching post wholesale ────────
			PartialContent::ContentPart(ContentPart::InputText(t)) => {
				post.set_text(t.text);
			}
			PartialContent::ContentPart(ContentPart::OutputText(t)) => {
				let text = if t.annotations.is_empty() {
					t.text
				} else {
					self.inline_output_text_annotations(&t.text, &t.annotations)
				};
				post.set_text(text);
			}
			PartialContent::ContentPart(ContentPart::Refusal(r)) => {
				post.set_text(r.refusal);
			}
			PartialContent::ContentPart(ContentPart::ReasoningText(r)) => {
				post.set_text(r.text);
			}
			PartialContent::ContentPart(ContentPart::SummaryText(s)) => {
				post.set_text(s.text);
			}

			// ── FunctionCall updates name and arguments ─────────────
			PartialContent::FunctionCall {
				name,
				arguments,
				call_id: _,
			} => {
				post.set_text(arguments);
				post.set_field("name", name);
			}

			// ── FunctionCallOutput updates output and call_id ───────
			PartialContent::FunctionCallOutput { output, call_id } => {
				post.set_text(output);
				post.set_field("call_id", call_id);
			}

			// ── ReasoningContent/Summary replace in place ───────────
			PartialContent::ReasoningContent { text, replay } => {
				post.set_text(text);
				if let Some(replay) = replay {
					post.set_replay(&replay)?;
				}
			}
			PartialContent::ReasoningSummary(text) => {
				post.set_text(text);
			}
			PartialContent::ModelChanged(_) => {
				bevybail!("a change of model is posted once, whole")
			}

			// ── Deltas append to the appropriate post type ──────────
			PartialContent::Delta(delta) => {
				// function call deltas append to arguments
				// text, refusal, reasoning content/summary all
				// store their content as text body
				// either way, all are just appending to the body
				post.push_str(&delta);
			}

			// ── TextDone overwrites text and caches original ────────
			PartialContent::TextDone { text, .. } => {
				self.annotation_inliner
					.set_original_text(key.clone(), text.clone());
				post.set_text(text);
			}

			// ── RefusalDone overwrites refusal body ─────────────────
			PartialContent::RefusalDone { refusal } => {
				post.set_text(refusal);
			}

			// ── ReasoningDone overwrites reasoning body ─────────────
			PartialContent::ReasoningDone { content } => {
				post.set_text(content);
			}

			// ── AnnotationAdded: re-render from original text ───────
			PartialContent::AnnotationAdded { annotation, .. } => {
				if let Some(rendered) =
					self.annotation_inliner.push_annotation(key, annotation)
				{
					post.set_text(rendered);
				}
			}

			// ── FunctionCallArgumentsDone overwrites arguments ──────
			PartialContent::FunctionCallArgumentsDone(args) => {
				post.set_text(args);
			}

			// ── Remaining ContentPart variants (images, files, etc)
			// are not expected as mutations to existing posts.
			other => {
				bevybail!(
					"Cannot apply {:?} to existing post",
					std::mem::discriminant(&other),
				)
			}
		}
		Ok(())
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// The changes `partials`, each a status and a text, make to one post.
	fn apply(
		map: &mut PostPartialMap,
		posts: &mut HashMap<PostId, LoadedPost>,
		thread: ThreadId,
		partials: &[(PostStatus, &str)],
	) -> PostChanges {
		let partials = partials.iter().map(|(status, text)| PostPartial {
			key: PostPartialKey::Single {
				responses_id: "text".into(),
			},
			status: *status,
			content: PartialContent::TextDone {
				text: text.to_string(),
				logprobs: Vec::new(),
			},
		});
		map.apply_posts(posts, &ActorId::AGENT, thread, partials)
			.unwrap()
	}

	/// A finished post is written to its store once, so nothing changes it.
	#[beet_core::test]
	fn a_finished_post_never_changes() {
		let mut map = PostPartialMap::new();
		let mut posts = default();
		let thread = ThreadId::now();
		for (partial, changed) in [
			((PostStatus::InProgress, "one"), true),
			((PostStatus::Completed, "one two"), true),
			((PostStatus::Interrupted, "one two"), false),
			((PostStatus::Completed, "three"), false),
		] {
			apply(&mut map, &mut posts, thread, &[partial])
				.is_empty()
				.xpect_eq(!changed);
		}
		let post = posts.values().next().unwrap();
		post.status().xpect_eq(PostStatus::Completed);
		post.to_string().xpect_eq("one two");
	}

	/// A post made and finished at once is created finished.
	#[beet_core::test]
	fn a_post_made_and_finished_at_once_is_created_finished() {
		let changes = apply(
			&mut PostPartialMap::new(),
			&mut default(),
			ThreadId::now(),
			&[
				(PostStatus::InProgress, "one"),
				(PostStatus::Completed, "one two"),
			],
		);
		changes.modified.len().xpect_eq(0);
		changes.created.len().xpect_eq(1);
		changes.created[0].status().xpect_eq(PostStatus::Completed);
	}
}
