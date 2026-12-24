//! [`MockS3`]: a bucket answering the calls an [`S3Store`] makes.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use beet_action::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use bytes::BytesMut;
use core::ops::Range;
use std::sync::Mutex;

/// One bucket held in memory behind S3's own protocol, path style as any
/// endpoint is, so an [`S3Store`] is tested through the requests it makes:
/// objects, ranges, conditional writes, listings and multipart uploads, each
/// answered with S3's status, headers and error codes. A signature is not
/// checked.
///
/// Clones share the bucket, so a test keeps one and reads what the server's
/// was asked.
#[derive(Default, Clone)]
pub struct MockS3 {
	state: Arc<Mutex<MockBucket>>,
}

#[derive(Default)]
struct MockBucket {
	created: bool,
	objects: BTreeMap<String, MockObject>,
	uploads: HashMap<String, MockUpload>,
	/// How many uploads were ever opened, each one's id.
	opened: usize,
	/// The longest body a request carried.
	largest_body: usize,
}

#[derive(Clone)]
struct MockObject {
	body: Bytes,
	/// Quoted, as S3 answers it.
	etag: String,
	/// What the upload recorded under `x-amz-meta-md5`.
	md5: Option<String>,
}

/// An upload opened and neither completed nor aborted.
struct MockUpload {
	key: String,
	md5: Option<String>,
	parts: BTreeMap<u32, Bytes>,
}

impl MockS3 {
	/// The metadata header an [`S3Store`] records a digest under.
	const MD5: &'static str = "x-amz-meta-md5";

	/// The bucket, as an http server's handler.
	pub fn action(&self) -> Action<Request, Response> {
		let this = self.clone();
		exchange_ext::handler_async(move |request| async move {
			this.answer(request).await
		})
	}

	/// How many uploads are open, each storing parts nobody sees.
	pub fn open_uploads(&self) -> usize {
		self.state.lock().unwrap().uploads.len()
	}

	/// How many parts the open uploads store.
	pub fn stored_parts(&self) -> usize {
		self.state
			.lock()
			.unwrap()
			.uploads
			.values()
			.map(|upload| upload.parts.len())
			.sum()
	}

	/// How many uploads were ever opened.
	pub fn uploads(&self) -> usize { self.state.lock().unwrap().opened }

	/// The longest body any request carried, in bytes.
	pub fn largest_body(&self) -> usize {
		self.state.lock().unwrap().largest_body
	}

	async fn answer(&self, request: Request) -> Response {
		let method = *request.method();
		let (parts, body) = request.into_parts();
		// a body cut short is an upload that never happened
		let Ok(body) = body.into_bytes().await else {
			return Self::error(StatusCode::BAD_REQUEST, "IncompleteBody");
		};
		let key = parts
			.path()
			.iter()
			.skip(1)
			.filter(|segment| !segment.is_empty())
			.map(|segment| segment.as_str())
			.collect::<Vec<_>>()
			.join("/");
		let mut bucket = self.state.lock().unwrap();
		bucket.largest_body = bucket.largest_body.max(body.len());
		match key.is_empty() {
			true => bucket.answer_bucket(method, &parts, &body),
			false if !bucket.created => {
				Self::error(StatusCode::NOT_FOUND, "NoSuchBucket")
			}
			false
				if parts.has_param("uploads")
					|| parts.has_param("uploadId") =>
			{
				bucket.answer_upload(method, &parts, key, body)
			}
			false => bucket.answer_object(method, &parts, key, body),
		}
	}

	fn error(status: StatusCode, code: &str) -> Response {
		Response::from_status(status).with_body(format!(
			"<Error><Code>{code}</Code><Message>{code}</Message></Error>"
		))
	}

	fn etag(bytes: &[u8]) -> String {
		format!("\"{}\"", digest_ext::hex::<md5::Md5>(bytes))
	}
}

impl MockBucket {
	/// The bucket's own calls: its lifecycle, a listing, a batch delete.
	fn answer_bucket(
		&mut self,
		method: HttpMethod,
		parts: &RequestParts,
		body: &[u8],
	) -> Response {
		if method == HttpMethod::Put {
			self.created = true;
			return Response::ok();
		}
		if !self.created {
			return MockS3::error(StatusCode::NOT_FOUND, "NoSuchBucket");
		}
		match method {
			HttpMethod::Head => Response::ok(),
			HttpMethod::Get => self.list(parts),
			HttpMethod::Post => {
				let request =
					BsxElement::parse_xml(&String::from_utf8_lossy(body))
						.unwrap();
				for key in request
					.children_named("Object")
					.filter_map(|object| object.text_at("Key"))
				{
					self.objects.remove(key);
				}
				Response::ok().with_body("<DeleteResult></DeleteResult>")
			}
			HttpMethod::Delete if !self.objects.is_empty() => {
				MockS3::error(StatusCode::CONFLICT, "BucketNotEmpty")
			}
			HttpMethod::Delete => {
				self.created = false;
				Response::from_status(StatusCode::NO_CONTENT)
			}
			_ => MockS3::error(
				StatusCode::METHOD_NOT_ALLOWED,
				"MethodNotAllowed",
			),
		}
	}

	/// `ListObjectsV2` in one page, its common prefixes split at a delimiter.
	fn list(&self, parts: &RequestParts) -> Response {
		let prefix = parts.get_param("prefix").unwrap_or_default();
		let delimiter = parts.get_param("delimiter");
		let mut folders = Vec::new();
		let mut contents = String::new();
		for (key, object) in &self.objects {
			let Some(rest) = key.strip_prefix(prefix) else {
				continue;
			};
			if let Some((folder, _)) =
				delimiter.and_then(|delimiter| rest.split_once(delimiter))
			{
				folders.push(format!("{prefix}{folder}/"));
				continue;
			}
			contents.push_str(&format!(
				"<Contents><Key>{}</Key><Size>{}</Size><ETag>{}</ETag></Contents>",
				html_ext::escape_xml_text(key),
				object.body.len(),
				html_ext::escape_xml_text(&object.etag),
			));
		}
		folders.dedup();
		let folders = folders
			.iter()
			.map(|folder| {
				format!(
					"<CommonPrefixes><Prefix>{}</Prefix></CommonPrefixes>",
					html_ext::escape_xml_text(folder)
				)
			})
			.collect::<String>();
		Response::ok().with_body(format!(
			"<ListBucketResult><IsTruncated>false</IsTruncated>{contents}{folders}</ListBucketResult>"
		))
	}

	/// The calls of a multipart upload.
	fn answer_upload(
		&mut self,
		method: HttpMethod,
		parts: &RequestParts,
		key: String,
		body: Bytes,
	) -> Response {
		let Some(id) = parts.get_param("uploadId") else {
			self.opened += 1;
			let id = format!("upload-{}", self.opened);
			self.uploads.insert(id.clone(), MockUpload {
				key,
				md5: parts
					.headers()
					.first_raw(MockS3::MD5)
					.map(ToString::to_string),
				parts: default(),
			});
			return Response::ok().with_body(format!(
				"<InitiateMultipartUploadResult><UploadId>{id}</UploadId></InitiateMultipartUploadResult>"
			));
		};
		let Some(upload) =
			self.uploads.get_mut(id).filter(|upload| upload.key == key)
		else {
			return MockS3::error(StatusCode::NOT_FOUND, "NoSuchUpload");
		};
		match method {
			HttpMethod::Put => {
				let number = parts
					.get_param("partNumber")
					.and_then(|number| number.parse().ok())
					.unwrap();
				let etag = MockS3::etag(&body);
				upload.parts.insert(number, body);
				Response::ok().with_header("etag", &etag)
			}
			HttpMethod::Post => {
				let upload = self.uploads.remove(id).unwrap();
				let count = upload.parts.len();
				let mut whole = BytesMut::new();
				for part in upload.parts.into_values() {
					whole.extend_from_slice(&part);
				}
				let body = whole.freeze();
				let etag = format!(
					"\"{}-{count}\"",
					MockS3::etag(&body).trim_matches('"')
				);
				self.objects.insert(key, MockObject {
					body,
					etag,
					md5: upload.md5,
				});
				Response::ok().with_body(
					"<CompleteMultipartUploadResult></CompleteMultipartUploadResult>",
				)
			}
			_ => {
				self.uploads.remove(id);
				Response::from_status(StatusCode::NO_CONTENT)
			}
		}
	}

	/// The calls on one object, under the condition its headers name.
	fn answer_object(
		&mut self,
		method: HttpMethod,
		parts: &RequestParts,
		key: String,
		body: Bytes,
	) -> Response {
		let headers = parts.headers();
		let found = self.objects.get(&key).cloned();
		let is_read = matches!(method, HttpMethod::Get | HttpMethod::Head);
		match (&found, headers.first_raw("if-match")) {
			(None, Some(_)) => {
				return MockS3::error(StatusCode::NOT_FOUND, "NoSuchKey");
			}
			(Some(found), Some(etag)) if etag != found.etag => {
				return MockS3::error(
					StatusCode::PRECONDITION_FAILED,
					"PreconditionFailed",
				);
			}
			_ => {}
		}
		if found.is_some() && headers.first_raw("if-none-match") == Some("*") {
			return MockS3::error(
				StatusCode::PRECONDITION_FAILED,
				"PreconditionFailed",
			);
		}
		match (method, found) {
			(HttpMethod::Put, _) => {
				let etag = MockS3::etag(&body);
				self.objects.insert(key, MockObject {
					body,
					etag: etag.clone(),
					md5: None,
				});
				Response::ok().with_header("etag", &etag)
			}
			(HttpMethod::Delete, _) => {
				self.objects.remove(&key);
				Response::from_status(StatusCode::NO_CONTENT)
			}
			(_, None) if is_read => match method {
				// a `HEAD` has no body to name its error in
				HttpMethod::Head => {
					Response::from_status(StatusCode::NOT_FOUND)
				}
				_ => MockS3::error(StatusCode::NOT_FOUND, "NoSuchKey"),
			},
			(HttpMethod::Head, Some(found)) => found
				.described()
				.with_header("content-length", &found.body.len().to_string()),
			(HttpMethod::Get, Some(found)) => {
				found.read(headers.first_raw("range"))
			}
			_ => MockS3::error(
				StatusCode::METHOD_NOT_ALLOWED,
				"MethodNotAllowed",
			),
		}
	}
}

impl MockObject {
	/// `200` with this object's headers and no body.
	fn described(&self) -> Response {
		let response = Response::ok().with_header("etag", &self.etag);
		match &self.md5 {
			Some(md5) => response.with_header(MockS3::MD5, md5),
			None => response,
		}
	}

	/// This object, or the `bytes=<first>-<last>` of it.
	fn read(&self, range: Option<&str>) -> Response {
		let Some(range) = range else {
			return self.described().with_body(self.body.clone());
		};
		let len = self.body.len() as u64;
		let (first, last) =
			range.trim_start_matches("bytes=").split_once('-').unwrap();
		let range = Range {
			start: first.parse::<u64>().unwrap(),
			end: (last.parse::<u64>().unwrap() + 1).min(len),
		};
		if range.start >= len {
			return MockS3::error(
				StatusCode::RANGE_NOT_SATISFIABLE,
				"InvalidRange",
			);
		}
		let content_range =
			format!("bytes {}-{}/{len}", range.start, range.end - 1);
		self.described()
			.with_status(StatusCode::PARTIAL_CONTENT)
			.with_header("content-range", &content_range)
			.with_body(WholeFiles::cut(&self.body, range))
	}
}
