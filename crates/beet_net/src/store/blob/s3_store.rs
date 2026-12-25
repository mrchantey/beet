use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use core::ops::Range;

/// AWS S3-backed store, holding its configuration as serializable fields.
/// Each call is an [`AwsClient`] request (`restXml`), signed as this store's
/// credential else the launch's own, in its region else the launch's else
/// `us-east-1` (S3 names a bucket's own region on a miss, and the client
/// follows it).
///
/// A body above [`S3Store::part_size`] goes up as a multipart upload, whose
/// etag is no MD5, so the upload records the body's MD5 as object metadata
/// and a [`BlobStat`] reads it back. An object another tool uploaded in parts
/// has no recorded digest, so a mirror copies it once and compares it after.
/// A file moves a part at a time both ways ([`BlobProvider::insert_from`],
/// [`BlobProvider::get_range`]), so a transfer holds one part in memory
/// whatever the object's size, and an object is seen only once its upload
/// completes.
#[derive(Debug, Clone, Component, Reflect, Get)]
#[reflect(Component)]
#[component(on_insert = BlobStore::on_insert::<Self>)]
pub struct S3Store {
	/// The S3 bucket name.
	bucket_name: SmolStr,
	/// The region this store's client is pinned to, else the launch's
	/// (`AWS_REGION`). A store built at the process boundary leaves it unset;
	/// one built from a declaration carries the region that declaration
	/// resolved.
	#[reflect(default)]
	region: Option<SmolStr>,
	/// Optional subfolder prefix for all keys.
	#[reflect(default)]
	subfolder: Option<FwdPath>,
	/// Optional S3 endpoint override. Unset uses the default AWS endpoint;
	/// set (with path-style addressing) targets an S3-compatible service such as
	/// Cloudflare R2. See [`S3Store::r2`].
	#[reflect(default)]
	endpoint: Option<SmolStr>,
	/// Whether the bucket's objects are anonymously readable at their url, so a
	/// static-file route may redirect a visitor straight to the bucket instead of
	/// streaming the bytes. Buckets are private unless a policy says otherwise,
	/// so this is `false` by default: claiming a url the bucket will not serve
	/// turns every static file into a redirect to a 403.
	#[reflect(default)]
	public: bool,
	/// The storage class every write lands in (`STANDARD_IA`, `GLACIER_IR`),
	/// else the bucket's default.
	#[reflect(default)]
	storage_class: Option<SmolStr>,
	/// Send every request unsigned, a read of a public bucket from a launch
	/// that holds no credential for it.
	#[reflect(default)]
	anonymous: bool,
	/// The size of each part of a multipart upload, and the body size above
	/// which one is used, else [`S3Store::DEFAULT_PART_SIZE`]. S3 refuses a
	/// part under 5 MiB but the last.
	#[reflect(default)]
	part_size: Option<u64>,
	/// An explicit credential, else the launch's own. Set for a bucket at
	/// another vendor (an R2 bucket under the token pair an apply parked)
	/// reached from a process whose ambient credentials are AWS's. Never
	/// reflected, and printed as its key id alone.
	#[reflect(ignore)]
	credentials: Option<AwsCredentials>,
	/// The shared credentials file profile requests are signed as, else the
	/// launch's own credential: how a box reaches an R2 bucket with the pair
	/// its fetch script wrote, its AWS key staying the default. Read on a
	/// native target alone, since only there is there a file to read; an
	/// explicit [`credentials`](Self::credentials) wins over it.
	#[reflect(default)]
	profile: Option<SmolStr>,
}

impl S3Store {
	/// The part size a multipart upload uses unless the store names one.
	pub const DEFAULT_PART_SIZE: u64 = BlobSource::PART_SIZE;
	/// The most parts S3 takes in one upload; a body that would need more
	/// sends larger parts.
	const MAX_PARTS: u64 = 10_000;
	/// The metadata header holding an object's MD5 hex digest, written on a
	/// multipart upload, whose etag carries none.
	const MD5_METADATA: &str = "x-amz-meta-md5";

	/// Create a new S3 store for the given bucket name and region.
	pub fn new(
		bucket_name: impl Into<SmolStr>,
		region: impl Into<SmolStr>,
	) -> Self {
		Self::new_default_region(bucket_name).with_region(region)
	}

	/// Create a store whose region the launch names, the process-boundary
	/// convention: a `--package=s3://<bucket>` names a bucket, not a region.
	///
	/// `pub(crate)` deliberately. A store is below [`Stack`] in the crate graph
	/// (`beet_infra` depends on `beet_net`, never the reverse), so it cannot
	/// resolve an ancestor stack's region and a region-less one spawned in a
	/// tree would silently ignore it. Stack-relative resolution belongs to the
	/// DECLARATION (`<S3BucketBlock/>`), whose attach observer
	/// hands the resolved region in. If a raw store ever does need it, the way
	/// to add it is an `InfraPlugin` observer: on add of an `S3Store` with no
	/// region, watch that entity for `Ready`, then walk up for a `Stack`
	/// ancestor and apply its region. That is deliberately not done today,
	/// because it would make an unset region mean two different things
	/// depending on whether `InfraPlugin` is linked.
	pub(crate) fn new_default_region(bucket_name: impl Into<SmolStr>) -> Self {
		Self {
			bucket_name: bucket_name.into(),
			region: None,
			subfolder: None,
			endpoint: None,
			public: false,
			storage_class: None,
			anonymous: false,
			part_size: None,
			credentials: None,
			profile: None,
		}
	}

	/// Pin this store's client to `region`.
	pub fn with_region(mut self, region: impl Into<SmolStr>) -> Self {
		self.region = Some(region.into());
		self
	}

	/// Create a store backed by Cloudflare R2 through its S3-compatible API. The
	/// endpoint is derived from the account id and the region is always `auto`;
	/// the client uses path-style addressing, as R2 requires. The deployed
	/// container reads the site through this exactly as it would from S3.
	pub fn r2(
		account_id: impl AsRef<str>,
		bucket_name: impl Into<SmolStr>,
	) -> Self {
		Self::new(bucket_name, "auto").with_endpoint(format!(
			"https://{}.r2.cloudflarestorage.com",
			account_id.as_ref()
		))
	}

	/// The store an `s3://` [`StoreUri`] names, erroring on any other kind. An
	/// `endpoint` (eg `https://<account>.r2.cloudflarestorage.com`) switches
	/// onto an S3-compatible service with region `auto`, so one binary serves
	/// identically on AWS S3 and R2; otherwise an unnamed region is the
	/// launch's, the process boundary's region convention (the deploy writes
	/// `Environment=AWS_REGION=..` into the unit). A `path_prefix` roots the
	/// store at one prefix of the bucket, and a `profile` signs as that
	/// profile ([`S3Store::profile`]).
	pub fn from_uri(uri: &StoreUri) -> Result<Self> {
		let StoreUri::S3 {
			name,
			path_prefix,
			endpoint,
			region,
			profile,
		} = uri
		else {
			bevybail!("store `{uri}` is not an s3:// bucket");
		};
		let store = match (endpoint, region) {
			(Some(endpoint), region) => {
				Self::new(name.clone(), region.as_deref().unwrap_or("auto"))
					.with_endpoint(endpoint.clone())
			}
			(None, Some(region)) => Self::new(name.clone(), region.clone()),
			(None, None) => Self::new_default_region(name.clone()),
		};
		let store = Self {
			profile: profile.clone(),
			..store
		};
		match path_prefix {
			Some(path_prefix) => store.with_subfolder(path_prefix.clone()),
			None => store,
		}
		.xok()
	}

	/// Set the subfolder prefix for all keys.
	pub fn with_subfolder(mut self, subfolder: impl Into<FwdPath>) -> Self {
		self.subfolder = Some(subfolder.into());
		self
	}

	/// Override the S3 endpoint, switching the client to path-style addressing for
	/// an S3-compatible service (eg Cloudflare R2, MinIO).
	pub fn with_endpoint(mut self, endpoint: impl Into<SmolStr>) -> Self {
		self.endpoint = Some(endpoint.into());
		self
	}

	/// Sign every request as `credentials` rather than the launch's own,
	/// see [`S3Store::credentials`].
	pub fn with_credentials(mut self, credentials: AwsCredentials) -> Self {
		self.credentials = Some(credentials);
		self
	}

	/// Sign every request as `profile` of the shared credentials file, see
	/// [`S3Store::profile`].
	pub fn with_profile(mut self, profile: impl Into<SmolStr>) -> Self {
		self.profile = Some(profile.into());
		self
	}

	/// Write every object in `storage_class` rather than the bucket's
	/// default, ie `STANDARD_IA` for a cold copy.
	pub fn with_storage_class(
		mut self,
		storage_class: impl Into<SmolStr>,
	) -> Self {
		self.storage_class = Some(storage_class.into());
		self
	}

	/// Upload a body larger than `part_size` bytes in parts of that size,
	/// see [`S3Store::part_size`].
	pub fn with_part_size(mut self, part_size: u64) -> Self {
		self.part_size = Some(part_size);
		self
	}

	/// Send every request unsigned: a public bucket read by a launch holding
	/// no credential for it.
	pub fn with_anonymous(mut self, anonymous: bool) -> Self {
		self.anonymous = anonymous;
		self
	}

	/// Declare the bucket's objects anonymously readable, so
	/// [`BlobProvider::public_url`] hands out its url and a static-file route
	/// redirects to the bucket rather than streaming through the runtime. Only true
	/// when a bucket policy (or an R2 custom domain) actually grants public read.
	pub fn with_public(mut self, public: bool) -> Self {
		self.public = public;
		self
	}

	/// The MD5 an S3 etag carries: the quoted hex digest of a single-part
	/// object, and nothing for a multipart upload, whose etag is a digest of
	/// digests no local file can reproduce.
	fn etag_md5(etag: Option<&str>) -> Option<SmolStr> {
		etag.map(|etag| etag.trim_matches('"'))
			.filter(|etag| !Self::is_multipart(etag))
			.map(SmolStr::new)
	}

	/// Whether `etag` is a multipart upload's, `<digest>-<parts>`.
	fn is_multipart(etag: &str) -> bool { etag.contains('-') }

	/// The stat a `HeadObject` answers: its size, and its MD5 by the etag
	/// else by the [`Self::MD5_METADATA`] a multipart upload recorded.
	fn head_stat(head: &Response) -> BlobStat {
		let headers = head.headers();
		BlobStat {
			size: headers
				.first_raw("content-length")
				.and_then(|length| length.parse().ok())
				.unwrap_or_default(),
			md5: Self::etag_md5(headers.first_raw("etag")).or_else(|| {
				headers.first_raw(Self::MD5_METADATA).map(SmolStr::new)
			}),
		}
	}

	/// `HeadObject` of `key`, `None` where there is no such object.
	async fn head(&self, key: &str) -> Result<Option<BlobStat>> {
		match self
			.send(AwsRequest::head("HeadObject", Self::key_path(key)))
			.await
		{
			Ok(head) => Some(Self::head_stat(&head)).xok(),
			Err(err) if AwsError::is(&err, &["NotFound", "NoSuchKey"]) => {
				None.xok()
			}
			Err(err) => Err(err),
		}
	}

	/// `PutObject` of `body` to `key`, in this store's storage class.
	async fn put_object(&self, key: &str, body: Bytes) -> Result {
		let request =
			AwsRequest::put("PutObject", Self::key_path(key)).with_body(body);
		self.send(self.as_object(request, key)).await?;
		().xok()
	}

	/// `request` writing the object at `key`: its media type, inferred from
	/// the key's extension so a public read serves it as what it is, and
	/// this store's storage class where it names one.
	fn as_object(&self, request: AwsRequest, key: &str) -> AwsRequest {
		let media_type = key
			.rsplit('/')
			.next()
			.and_then(|name| name.rsplit_once('.'))
			.map_or(MediaType::Bytes, |(_, ext)| {
				MediaType::from_extension(ext)
			});
		let request = request.with_header("content-type", media_type.as_str());
		match &self.storage_class {
			Some(class) => {
				request.with_header("x-amz-storage-class", class.as_str())
			}
			None => request,
		}
	}

	/// The size of each part of an upload of `len` bytes, the store's part
	/// size unless that would need more than S3's part limit.
	fn part_size_for(&self, len: u64) -> u64 {
		self.part_size
			.unwrap_or(Self::DEFAULT_PART_SIZE)
			.max(len.div_ceil(Self::MAX_PARTS))
	}

	/// `source` as a multipart upload to `key`, its MD5 recorded as the
	/// object's [`Self::MD5_METADATA`] so a mirror can still compare it. An
	/// upload that fails or is dropped is aborted, so no orphaned parts are
	/// stored.
	async fn insert_parts(&self, key: &str, source: BlobSource) -> Result {
		let path = Self::key_path(key);
		let source = source
			.clone()
			.with_part_size(self.part_size_for(source.size()));
		// 1. open the upload, recording the whole file's digest
		let open = AwsRequest::post("CreateMultipartUpload", &path)
			.with_flag("uploads")
			.with_header(Self::MD5_METADATA, source.md5().await?);
		let upload_id = self
			.send_xml(self.as_object(open, key))
			.await?
			.text_at("UploadId")
			.map(ToString::to_string)
			.ok_or_else(|| {
				bevyhow!("s3 opened an upload of `{key}` with no id")
			})?;
		let upload = MultipartUpload {
			store: self.clone(),
			path,
			upload_id: Some(upload_id.clone()),
		};
		// 2. send every part, then join them
		let sent = async {
			let etags =
				self.send_parts(&upload.path, &upload_id, &source).await?;
			self.complete_parts(key, &upload.path, &upload_id, &etags)
				.await
		}
		.await;
		// 3. abort on any failure
		match sent {
			Ok(()) => upload.completed(),
			Err(_) => upload.abort().await,
		}
		sent
	}

	/// Each part of `source` by `UploadPart`, one in memory at a time,
	/// answering their etags in order.
	async fn send_parts(
		&self,
		path: &str,
		upload_id: &str,
		source: &BlobSource,
	) -> Result<Vec<SmolStr>> {
		let mut parts = source.parts();
		let mut etags = Vec::new();
		while let Some(part) = parts.next().await? {
			let request = AwsRequest::put("UploadPart", path)
				.with_query("partNumber", (etags.len() + 1).to_string())
				.with_query("uploadId", upload_id)
				.with_body(part);
			let response = self.send(request).await?;
			etags.push(Self::version_of(&response, path)?.as_str().into());
		}
		etags.xok()
	}

	/// `CompleteMultipartUpload`, joining the parts `etags` name in order.
	async fn complete_parts(
		&self,
		key: &str,
		path: &str,
		upload_id: &str,
		etags: &[SmolStr],
	) -> Result {
		let parts = etags
			.iter()
			.enumerate()
			.map(|(index, etag)| {
				format!(
					"<Part><ETag>{etag}</ETag><PartNumber>{}</PartNumber></Part>",
					index + 1
				)
			})
			.collect::<String>();
		let request = AwsRequest::post("CompleteMultipartUpload", path)
			.with_query("uploadId", upload_id)
			.with_xml(format!(
				r#"<CompleteMultipartUpload xmlns="http://s3.amazonaws.com/doc/2006-03-01/">{parts}</CompleteMultipartUpload>"#
			));
		let answer = self.send_xml(request).await?;
		// S3 can answer a failed completion with a 200 and an error body
		if answer.local_name() == "Error" {
			bevybail!(
				"s3 refused to complete the upload of `{key}`: {}",
				answer.text_at("Message").unwrap_or_default()
			);
		}
		().xok()
	}

	/// The region requests go to: this store's, else the launch's, else
	/// `us-east-1`, where S3 answers a miss with the bucket's own.
	fn resolved_region(&self) -> SmolStr {
		self.region
			.clone()
			.or_else(AwsClient::launch_region)
			.unwrap_or_else(|| "us-east-1".into())
	}

	/// The client this store calls through: its endpoint, region and
	/// credential.
	fn client(&self) -> AwsClient {
		let client = AwsClient::new(AwsService::S3, self.resolved_region());
		let client = match &self.endpoint {
			Some(endpoint) => client.with_endpoint(endpoint),
			None => client,
		};
		match (self.anonymous, &self.credentials, &self.profile) {
			(true, _, _) => client.anonymous(),
			(false, Some(credentials), _) => {
				client.with_credentials(credentials.clone())
			}
			#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
			(false, None, Some(profile)) => {
				client.with_credentials(AwsCredentialSource::new(
					SharedFileCredentials::from_env_as(profile.clone()),
				))
			}
			_ => client,
		}
	}

	/// `request` against this store's bucket.
	async fn send(&self, request: AwsRequest) -> Result<Response> {
		self.client()
			.send(request.with_bucket(self.bucket_name.clone()))
			.await
	}

	/// `request` against this store's bucket, answering its xml.
	async fn send_xml(&self, request: AwsRequest) -> Result<BsxElement> {
		BsxElement::parse_xml(&self.send(request).await?.text().await?)
	}


	/// Every page of `ListObjectsV2` under `prefix`, split at `delimiter`
	/// where one is given.
	async fn list_pages(
		&self,
		prefix: Option<&str>,
		delimiter: Option<&str>,
	) -> Result<Vec<BsxElement>> {
		let mut pages = Vec::new();
		let mut continuation_token: Option<String> = None;
		loop {
			let mut request = AwsRequest::get("ListObjectsV2", "/")
				.with_query("list-type", "2");
			if let Some(prefix) = prefix {
				request = request.with_query("prefix", prefix);
			}
			if let Some(delimiter) = delimiter {
				request = request.with_query("delimiter", delimiter);
			}
			if let Some(token) = continuation_token.take() {
				request = request.with_query("continuation-token", token);
			}
			let page = self.send_xml(request).await?;
			let truncated = page.text_at("IsTruncated") == Some("true");
			continuation_token = page
				.text_at("NextContinuationToken")
				.map(ToString::to_string);
			pages.push(page);
			if !truncated || continuation_token.is_none() {
				break;
			}
		}
		pages.xok()
	}

	/// Every object under this store's prefix with its size and MD5, paged
	/// through `ListObjectsV2`. A listing carries no metadata, so each
	/// multipart object is asked for its recorded MD5 by `HeadObject`.
	async fn list_objects(&self) -> Result<Vec<(FwdPath, BlobStat)>> {
		let prefix = self
			.subfolder
			.as_ref()
			.map(|subfolder| format!("{subfolder}/"));
		let listed = self
			.list_pages(prefix.as_deref(), None)
			.await?
			.iter()
			.flat_map(|page| page.children_named("Contents"))
			.filter_map(|object| {
				let key = object.text_at("Key")?;
				let rel = match &prefix {
					Some(prefix) => key.strip_prefix(prefix.as_str())?,
					None => key,
				};
				let etag = object.text_at("ETag").unwrap_or_default();
				let stat = BlobStat {
					size: object
						.text_at("Size")
						.and_then(|size| size.parse().ok())
						.unwrap_or_default(),
					md5: Self::etag_md5(Some(etag)),
				};
				Some(FwdPath::new(rel).map(|rel| {
					(key.to_string(), rel, stat, Self::is_multipart(etag))
				}))
			})
			.collect::<Result<Vec<_>>>()?;
		async_ext::try_join_all_bounded(
			BlobStore::GET_ALL_CONCURRENCY,
			listed.into_iter().map(
				async |(key, rel, stat, multipart)| -> Result<(FwdPath, BlobStat)> {
					if !multipart {
						return (rel, stat).xok();
					}
					// gone since the listing: no digest, so a mirror copies
					let md5 = self.head(&key).await?.and_then(|head| head.md5);
					(rel, BlobStat { md5, ..stat }).xok()
				},
			),
		)
		.await
	}

	/// Construct the full S3 URI including optional subfolder.
	pub fn s3_uri(&self) -> String {
		match &self.subfolder {
			Some(subfolder) => {
				format!("s3://{}/{}/", self.bucket_name, subfolder)
			}
			None => format!("s3://{}/", self.bucket_name),
		}
	}

	/// Turn object versioning on for this store's bucket.
	///
	/// A bucket whose objects are overwritten in place (a tofu state, a
	/// mirrored manifest) has no undo without this, so the caller that CREATES
	/// such a bucket sets it as part of creating it. Only then: a bucket
	/// somebody later turned versioning off on is left the way they left it,
	/// and nothing re-asserts it on every run.
	///
	/// Versions are kept, with no expiry rule: how long an old version is
	/// worth keeping is the bucket's own declaration to make, not this call's.
	pub async fn set_object_versioning(&self) -> Result {
		self.send(
			AwsRequest::put("PutBucketVersioning", "/")
				.with_flag("versioning")
				.with_xml(
					"<VersioningConfiguration \
					xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
					<Status>Enabled</Status></VersioningConfiguration>",
				)
				.xmap(Self::with_content_md5),
		)
		.await?;
		Ok(())
	}

	/// Block every form of public access to this store's bucket, the
	/// account-level guard a bucket that must never serve anonymously sets
	/// when it is created.
	pub async fn block_public_access(&self) -> Result {
		self.send(
			AwsRequest::put("PutPublicAccessBlock", "/")
				.with_flag("publicAccessBlock")
				.with_xml(
					"<PublicAccessBlockConfiguration \
					xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
					<BlockPublicAcls>true</BlockPublicAcls>\
					<IgnorePublicAcls>true</IgnorePublicAcls>\
					<BlockPublicPolicy>true</BlockPublicPolicy>\
					<RestrictPublicBuckets>true</RestrictPublicBuckets>\
					</PublicAccessBlockConfiguration>",
				)
				.xmap(Self::with_content_md5),
		)
		.await?;
		Ok(())
	}

	/// Delete every object under this store's prefix, a thousand per
	/// `DeleteObjects` (the most one takes), answering how many went. A bucket
	/// that does not exist holds nothing, so it answers zero.
	pub async fn clear(&self) -> Result<usize> {
		let prefix = self
			.subfolder
			.as_ref()
			.map(|subfolder| format!("{subfolder}/"));
		let pages = match self.list_pages(prefix.as_deref(), None).await {
			Ok(pages) => pages,
			Err(err) if AwsError::is(&err, &["NoSuchBucket"]) => return Ok(0),
			Err(err) => return Err(err),
		};
		let keys = pages
			.iter()
			.flat_map(|page| page.children_named("Contents"))
			.filter_map(|object| object.text_at("Key").map(ToString::to_string))
			.collect::<Vec<_>>();
		for batch in keys.chunks(1000) {
			let objects = batch
				.iter()
				.map(|key| {
					format!(
						"<Object><Key>{}</Key></Object>",
						html_ext::escape_xml_text(key)
					)
				})
				.collect::<String>();
			let deleted = self
				.send_xml(
					AwsRequest::post("DeleteObjects", "/")
						.with_flag("delete")
						.with_xml(format!(
							"<Delete xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
							<Quiet>true</Quiet>{objects}</Delete>"
						))
						.xmap(Self::with_content_md5),
				)
				.await?;
			if let Some(error) = deleted.child("Error") {
				bevybail!(
					"DeleteObjects could not delete `{}`: {} {}",
					error.text_at("Key").unwrap_or_default(),
					error.text_at("Code").unwrap_or_default(),
					error.text_at("Message").unwrap_or_default()
				);
			}
		}
		keys.len().xok()
	}

	/// The region this store's bucket actually lives in, or `None` when there
	/// is no such bucket. `GetBucketLocation` answers from any regional
	/// endpoint, so this is the one call that says where a bucket is without
	/// being told first; S3 reports `us-east-1` as an empty constraint.
	pub async fn bucket_region(&self) -> Result<Option<SmolStr>> {
		match self
			.send_xml(
				AwsRequest::get("GetBucketLocation", "/").with_flag("location"),
			)
			.await
		{
			Ok(location) => match location.text().trim() {
				"" => SmolStr::new("us-east-1"),
				region => SmolStr::new(region),
			}
			.xsome()
			.xok(),
			Err(err) if AwsError::is(&err, &["NoSuchBucket"]) => Ok(None),
			Err(err) => Err(err),
		}
	}

	/// `request` carrying its body's `Content-MD5`, which S3 requires of a
	/// configuration write and a batch delete.
	fn with_content_md5(request: AwsRequest) -> AwsRequest {
		use base64::Engine;
		use md5::Digest;
		let digest = md5::Md5::digest(request.body());
		let encoded = base64::engine::general_purpose::STANDARD.encode(digest);
		request.with_header("content-md5", encoded)
	}

	/// `request` carrying `condition` as its conditional header.
	fn with_condition(
		request: AwsRequest,
		condition: &BlobCondition,
	) -> AwsRequest {
		match condition {
			BlobCondition::Any => request,
			BlobCondition::Absent => request.with_header("if-none-match", "*"),
			BlobCondition::Matches(version) => {
				request.with_header("if-match", version.as_str())
			}
		}
	}

	/// Whether `err` is a failed conditional write: `412`, or `409` for one
	/// racing another.
	fn is_conflict(err: &BevyError) -> bool {
		AwsError::is(err, &["PreconditionFailed", "ConditionalRequestConflict"])
	}

	/// The version a response's `ETag` names.
	fn version_of(response: &Response, key: &str) -> Result<BlobVersion> {
		match response.headers().first_raw("etag") {
			Some(etag) => BlobVersion::new(etag).xok(),
			None => bevybail!("s3 answered `{key}` without an etag"),
		}
	}

	/// Resolve the S3 object key from a [`FwdPath`].
	fn resolve_key(&self, path: &FwdPath) -> String {
		match &self.subfolder {
			Some(sub) => format!("{}/{}", sub, path),
			None => path.to_string(),
		}
	}

	/// The request path of `key`.
	fn key_path(key: &str) -> String { format!("/{key}") }
}

impl StoreBackend for S3Store {
	fn id(&self) -> &'static str { "s3" }

	fn describe(&self) -> String {
		match &self.region {
			Some(region) => format!("{} ({region})", self.root_key()),
			None => self.root_key().to_string(),
		}
	}

	fn region(&self) -> Option<String> {
		self.region.as_ref().map(ToString::to_string)
	}

	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		Box::pin(async move {
			match this.send(AwsRequest::head("HeadBucket", "/")).await {
				Ok(_) => true.xok(),
				Err(err)
					if AwsError::is(&err, &["NotFound", "NoSuchBucket"]) =>
				{
					false.xok()
				}
				Err(err) => Err(err),
			}
		})
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			// the RESOLVED region, so an unpinned store creates the bucket
			// where its own requests will land. us-east-1 is S3's default
			// region and rejects an explicit LocationConstraint; all other
			// regions (and R2's `auto`) take it or ignore it.
			let region = this.resolved_region();
			let request = AwsRequest::put("CreateBucket", "/");
			let request = match region.as_str() {
				"us-east-1" => request,
				region => request.with_xml(format!(
					"<CreateBucketConfiguration \
					xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
					<LocationConstraint>{}</LocationConstraint>\
					</CreateBucketConfiguration>",
					html_ext::escape_xml_text(region)
				)),
			};
			this.send(request).await?;
			().xok()
		})
	}

	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			// only empty buckets can be deleted, so remove all objects first
			S3Store {
				subfolder: None,
				..this.clone()
			}
			.clear()
			.await?;
			this.send(AwsRequest::delete("DeleteBucket", "/")).await?;
			().xok()
		})
	}
}

impl BlobProvider for S3Store {
	fn box_clone(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }

	fn with_subfolder(&self, path: FwdPath) -> Box<dyn BlobProvider> {
		Box::new(S3Store {
			subfolder: Some(match &self.subfolder {
				Some(existing) => existing.join(&path),
				None => path,
			}),
			..self.clone()
		})
	}

	fn base(&self) -> Box<dyn BlobProvider> {
		Box::new(S3Store {
			subfolder: None,
			..self.clone()
		})
	}

	fn root_key(&self) -> SmolStr { format!("s3:{}", self.bucket_name).into() }

	/// `PutObject`, or a multipart upload for a body above
	/// [`S3Store::part_size`].
	fn insert(&self, path: &FwdPath, body: Bytes) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let key = self.resolve_key(path);
		Box::pin(async move {
			let len = body.len() as u64;
			match len > this.part_size_for(len) {
				true => {
					let source = BlobSource::of_bytes(body).await?;
					this.insert_parts(&key, source).await
				}
				false => this.put_object(&key, body).await,
			}
		})
	}

	/// `PutObject`, or for a file above [`S3Store::part_size`] a multipart
	/// upload, each part read as the last is sent.
	fn insert_from(
		&self,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let key = self.resolve_key(path);
		Box::pin(async move {
			match source.size() > this.part_size_for(source.size()) {
				true => this.insert_parts(&key, source).await,
				false => {
					this.put_object(&key, source.into_bytes().await?).await
				}
			}
		})
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		let this = self.clone();
		Box::pin(async move {
			this.list_objects()
				.await?
				.into_iter()
				.map(|(path, _)| path)
				.collect::<Vec<_>>()
				.xok()
		})
	}

	/// One listing answers every stat: `ListObjectsV2` carries each object's
	/// size and etag, so a mirror of a whole prefix costs one round trip per
	/// page rather than one `HeadObject` per key.
	fn list_stats(&self) -> SendBoxedFuture<Result<Vec<(FwdPath, BlobStat)>>> {
		let this = self.clone();
		Box::pin(async move { this.list_objects().await })
	}

	/// `ListObjectsV2` with a `/` delimiter: the common prefixes are the
	/// folders, the contents the files, one page per thousand.
	fn list_folder(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<BlobFolder>> {
		let this = self.clone();
		let prefix = match path.as_str().is_empty() {
			true => this
				.subfolder
				.as_ref()
				.map(|subfolder| format!("{subfolder}/")),
			false => Some(format!("{}/", this.resolve_key(path))),
		};
		Box::pin(async move {
			let strip = |key: &str| {
				let rest = match &prefix {
					Some(prefix) => key.strip_prefix(prefix.as_str())?,
					None => key,
				};
				rest.trim_end_matches('/').xmap(SmolStr::new).xsome()
			};
			let mut listing = BlobFolder::default();
			for page in this.list_pages(prefix.as_deref(), Some("/")).await? {
				listing.folders.extend(
					page.children_named("CommonPrefixes")
						.filter_map(|common| strip(common.text_at("Prefix")?)),
				);
				listing.files.extend(
					page.children_named("Contents")
						.filter_map(|object| strip(object.text_at("Key")?))
						.filter(|name| !name.is_empty()),
				);
			}
			listing.dedup().xok()
		})
	}

	/// `HeadObject`: the size and MD5 without the body.
	fn stat(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobStat>>> {
		let this = self.clone();
		let key = self.resolve_key(path);
		Box::pin(async move { this.head(&key).await })
	}

	fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
		let this = self.clone();
		let key = self.resolve_key(path);
		Box::pin(async move {
			// a missing key is a miss, not a failure: the served 404 is the whole
			// difference between a static host and a broken one.
			match this
				.send(AwsRequest::get("GetObject", Self::key_path(&key)))
				.await
			{
				Ok(response) => response.body.into_bytes().await,
				Err(err) if AwsError::is(&err, &["NoSuchKey", "NotFound"]) => {
					Err(BlobStore::not_found(&key))
				}
				Err(err) => Err(err),
			}
		})
	}

	/// A ranged `GetObject`.
	fn get_range(
		&self,
		path: &FwdPath,
		range: Range<u64>,
	) -> SendBoxedFuture<Result<Bytes>> {
		if range.is_empty() {
			return Box::pin(async { Bytes::new().xok() });
		}
		let this = self.clone();
		let key = self.resolve_key(path);
		let request = AwsRequest::get("GetObject", Self::key_path(&key))
			.with_header(
				"range",
				format!("bytes={}-{}", range.start, range.end - 1),
			);
		Box::pin(async move {
			match this.send(request).await {
				Ok(response) => response.body.into_bytes().await,
				// it starts past the object's end
				Err(err) if AwsError::is(&err, &["InvalidRange"]) => {
					Bytes::new().xok()
				}
				Err(err) if AwsError::is(&err, &["NoSuchKey", "NotFound"]) => {
					Err(BlobStore::not_found(&key))
				}
				Err(err) => Err(err),
			}
		})
	}

	fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
		let stat = self.stat(path);
		Box::pin(async move { stat.await.map(|stat| stat.is_some()) })
	}

	fn remove(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let key = self.resolve_key(path);
		let path = path.clone();
		Box::pin(async move {
			match this.exists(&path).await? {
				true => {
					this.send(AwsRequest::delete(
						"DeleteObject",
						Self::key_path(&key),
					))
					.await?;
					().xok()
				}
				false => Err(BlobStore::not_found(&key)),
			}
		})
	}

	fn conditional_writes(&self) -> bool { true }

	/// `HeadObject`, the version its `ETag`.
	fn version(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobVersion>>> {
		let this = self.clone();
		let key = self.resolve_key(path);
		Box::pin(async move {
			match this
				.send(AwsRequest::head("HeadObject", Self::key_path(&key)))
				.await
			{
				Ok(head) => Self::version_of(&head, &key)?.xsome().xok(),
				Err(err) if AwsError::is(&err, &["NoSuchKey", "NotFound"]) => {
					None.xok()
				}
				Err(err) => Err(err),
			}
		})
	}

	/// `GetObject`, the version its `ETag`.
	fn get_versioned(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<(Bytes, BlobVersion)>>> {
		let this = self.clone();
		let key = self.resolve_key(path);
		Box::pin(async move {
			match this
				.send(AwsRequest::get("GetObject", Self::key_path(&key)))
				.await
			{
				Ok(response) => {
					let version = Self::version_of(&response, &key)?;
					Some((response.body.into_bytes().await?, version)).xok()
				}
				Err(err) if AwsError::is(&err, &["NoSuchKey", "NotFound"]) => {
					None.xok()
				}
				Err(err) => Err(err),
			}
		})
	}

	/// `PutObject` with `If-None-Match: *` or `If-Match: <etag>`, which S3
	/// and R2 check and write as one step, answering `412` (or `409` for a
	/// write racing another conditional one) when the condition fails.
	fn insert_if(
		&self,
		path: &FwdPath,
		body: Bytes,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result<BlobVersion>> {
		let this = self.clone();
		let key = self.resolve_key(path);
		let path = path.clone();
		let request =
			AwsRequest::put("PutObject", Self::key_path(&key)).with_body(body);
		let request =
			Self::with_condition(self.as_object(request, &key), &condition);
		Box::pin(async move {
			match this.send(request).await {
				Ok(response) => Self::version_of(&response, &key),
				Err(err) if Self::is_conflict(&err) => {
					Err(BlobConflict::error(&path))
				}
				Err(err) => Err(err),
			}
		})
	}

	/// `DeleteObject` with `If-Match: <etag>` for a version, a `HeadObject`
	/// first for absence; a missing object under [`BlobCondition::Any`] is
	/// already removed.
	fn remove_if(
		&self,
		path: &FwdPath,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let key = self.resolve_key(path);
		let path = path.clone();
		Box::pin(async move {
			if condition == BlobCondition::Absent {
				return match this.exists(&path).await? {
					true => Err(BlobConflict::error(&path)),
					false => Ok(()),
				};
			}
			let request = Self::with_condition(
				AwsRequest::delete("DeleteObject", Self::key_path(&key)),
				&condition,
			);
			match this.send(request).await {
				Ok(_) => Ok(()),
				Err(err)
					if Self::is_conflict(&err)
						|| (matches!(condition, BlobCondition::Matches(_))
							&& AwsError::is(&err, &[
								"NoSuchKey",
								"NotFound",
							])) =>
				{
					Err(BlobConflict::error(&path))
				}
				Err(err) => Err(err),
			}
		})
	}

	fn public_url(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<String>>> {
		if !self.public {
			// a private bucket has no anonymous url, so the caller streams the
			// bytes rather than redirecting a visitor into a 403.
			return Box::pin(async move { None.xok() });
		}
		let key = self.resolve_key(path);
		let public_url = match &self.endpoint {
			// path-style URL against the override endpoint (eg the R2 S3 API). A
			// truly public URL needs a custom domain or r2.dev binding.
			Some(endpoint) => format!(
				"{}/{}/{key}",
				endpoint.trim_end_matches('/'),
				self.bucket_name
			),
			// virtual-hosted AWS S3 URL, regional when this store names its
			// region, else the global endpoint (which redirects to it).
			None => match &self.region {
				Some(region) => format!(
					"https://{}.s3.{region}.amazonaws.com/{key}",
					self.bucket_name
				),
				None => format!(
					"https://{}.s3.amazonaws.com/{key}",
					self.bucket_name
				),
			},
		};
		Box::pin(async move { Some(public_url).xok() })
	}
}

/// A multipart upload S3 holds open, aborted unless it
/// [`completed`](Self::completed): a transfer dropped part way, ie by the
/// failure of another beside it, leaves no parts the bucket goes on storing.
struct MultipartUpload {
	store: S3Store,
	/// The object's request path.
	path: String,
	/// `None` once the upload is completed or aborted.
	upload_id: Option<String>,
}

impl MultipartUpload {
	/// The object is in place, so there is nothing to abort.
	fn completed(mut self) { self.upload_id = None; }

	/// Abort now, a failure to a warning: the transfer's own error is the one
	/// to answer.
	async fn abort(mut self) {
		if let Some(upload_id) = self.upload_id.take() {
			Self::send_abort(&self.store, &self.path, &upload_id).await;
		}
	}

	async fn send_abort(store: &S3Store, path: &str, upload_id: &str) {
		let abort = AwsRequest::delete("AbortMultipartUpload", path)
			.with_query("uploadId", upload_id);
		if let Err(err) = store.send(abort).await {
			warn!("s3 upload of `{path}` failed and was not aborted: {err}");
		}
	}
}

impl Drop for MultipartUpload {
	/// The transfer was dropped mid way, and a drop cannot wait: the abort is
	/// sent from a thread of its own, or the page's own loop on wasm.
	fn drop(&mut self) {
		let Some(upload_id) = self.upload_id.take() else {
			return;
		};
		let store = self.store.clone();
		let path = core::mem::take(&mut self.path);
		let abort = async move {
			Self::send_abort(&store, &path, &upload_id).await;
		};
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				wasm_bindgen_futures::spawn_local(abort);
			} else {
				std::thread::spawn(move || async_ext::block_on(abort));
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A key pair is never printed, by the store or on its own.
	#[beet_core::test]
	fn credentials_debug_redacts() {
		let store = S3Store::r2("acct", "bucket")
			.with_credentials(AwsCredentials::new("AKIA", "hunter2"));
		format!("{store:?}")
			.xpect_contains("AKIA")
			.xnot()
			.xpect_contains("hunter2");
	}

	/// An object is written as the media type its key's extension names, so
	/// a public read serves it as such rather than as `binary/octet-stream`.
	#[beet_core::test]
	fn writes_media_type() {
		let store = S3Store::new("bucket", "us-west-2");
		let written = |key: &str| {
			format!(
				"{:?}",
				store.as_object(AwsRequest::put("PutObject", key), key)
			)
		};
		written("@pete/headshot.JPG")
			.xpect_contains(r#"("content-type", "image/jpeg")"#);
		written("v1.2/no-extension")
			.xpect_contains(r#"("content-type", "application/octet-stream")"#);
	}

	/// The store suite against AWS, in the bucket the root entry's `test`
	/// stage provisions (`beet --entry=. test/deploy`), as the `beet` package's
	/// deploy credential.
	#[beet_core::test(timeout_ms = 120_000)]
	#[ignore = "hits remote s3"]
	async fn works() {
		store_test::run_objects(&BlobStore::new(S3Store::new(
			"beet--test--store",
			"us-west-2",
		)))
		.await;
	}

	/// The test bucket under `subfolder`, its parts the 5 MiB S3's minimum.
	fn multipart_store(subfolder: FwdPath) -> BlobStore {
		BlobStore::new(
			S3Store::new("beet--test--store", "us-west-2")
				.with_subfolder(subfolder)
				.with_part_size(5 * 1024 * 1024),
		)
	}

	/// 11 MiB, three parts of [`multipart_store`].
	fn large_body() -> Bytes {
		(0..11 * 1024 * 1024)
			.map(|index| (index % 251) as u8)
			.collect::<Vec<_>>()
			.xmap(Bytes::from)
	}

	/// A body above the part size goes up in parts, and its stat, by
	/// `HeadObject` and by listing, still carries its MD5, so a mirror
	/// skips it next time.
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "hits remote s3"]
	async fn multipart_keeps_its_md5() {
		let store = multipart_store(fwd_path!("multipart"));
		let body = large_body();
		let path = fwd_path!("large.bin");
		store.insert(&path, body.clone()).await.unwrap();
		let stat = BlobStat::of(&body);
		store
			.stat(&path)
			.await
			.unwrap()
			.xpect_eq(Some(stat.clone()));
		store
			.list_stats()
			.await
			.unwrap()
			.xpect_eq(vec![(path.clone(), stat)]);
		store.get(&path).await.unwrap().xpect_eq(body);
		store.remove(&path).await.unwrap();
	}

	/// A file above the part size goes up and comes back a part at a time,
	/// keeping its MD5.
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "hits remote s3"]
	async fn files_stream_by_part() {
		let store = multipart_store(fwd_path!("multipart-files"));
		let body = large_body();
		let path = fwd_path!("large.bin");
		let source = BlobSource::of_bytes(body.clone()).await.unwrap();
		store.insert_from(&path, source).await.unwrap();
		store
			.stat(&path)
			.await
			.unwrap()
			.xpect_eq(Some(BlobStat::of(&body)));
		let fetched = BlobStore::temp();
		fetched
			.insert_from(&path, BlobSource::open(&store, &path).await.unwrap())
			.await
			.unwrap();
		fetched.get(&path).await.unwrap().xpect_eq(body);
		store.remove(&path).await.unwrap();
	}

	/// A bucket on a real loopback listener and the store over it, its parts
	/// of 100 bytes.
	#[cfg(all(
		feature = "hyper",
		feature = "ureq",
		not(target_arch = "wasm32")
	))]
	fn mock() -> (MockS3, S3Store) {
		let mock = MockS3::default();
		let (mut server, on_spawn) =
			HttpServer::bind_loopback(HttpServer::start_hyper_on);
		// leave the process-global loopback port to whoever owns it
		server.canonical = false;
		let store = S3Store::new("bucket", "us-east-1")
			.with_endpoint(server.local_url())
			.with_credentials(AwsCredentials::new("beetmania", "secret"))
			.with_part_size(100);
		let action = mock.action();
		std::thread::spawn(move || {
			App::new()
				.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin))
				.spawn((server, on_spawn, children![action]))
				.run();
		});
		(mock, store)
	}

	/// The store suite through S3's protocol, no network.
	#[cfg(all(
		feature = "hyper",
		feature = "ureq",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	async fn runs_against_a_mock() { store_test::run(mock().1).await; }

	/// A file moves through a multipart upload and back by range, no request
	/// carrying more than a part, its digest kept.
	#[cfg(all(
		feature = "hyper",
		feature = "ureq",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	async fn a_file_moves_by_parts() {
		let (mock, store) = mock();
		let store = BlobStore::new(store);
		store.store_create().await.unwrap();
		let body = (0..1050)
			.map(|index| (index % 251) as u8)
			.collect::<Vec<_>>()
			.xmap(Bytes::from);
		let path = fwd_path!("films/large.bin");
		let source = BlobSource::of_bytes(body.clone()).await.unwrap();
		store.insert_from(&path, source).await.unwrap();
		mock.uploads().xpect_eq(1);
		mock.open_uploads().xpect_eq(0);
		// the completion names eleven parts, longer than any one of them
		mock.largest_body().xpect_less_than(body.len());
		let source = BlobSource::open(&store, &path).await.unwrap();
		source.stat().clone().xpect_eq(BlobStat::of(&body));
		let counting = CountingBlobStore::new(BlobStore::temp());
		counting
			.insert_from(&path, source.with_part_size(100))
			.await
			.unwrap();
		counting.get(&path).await.unwrap().xpect_eq(body);
	}

	/// An upload that fails, and one dropped part way, leave the object as it
	/// was and nothing the bucket goes on storing.
	#[cfg(all(
		feature = "hyper",
		feature = "ureq",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	async fn an_unfinished_upload_is_aborted() {
		let (mock, s3) = mock();
		let store = BlobStore::new(s3);
		store.store_create().await.unwrap();
		let path = fwd_path!("large.bin");
		store.insert(&path, "first").await.unwrap();
		let source = BlobSource::of_bytes(vec![7; 1050].into()).await.unwrap();
		// 1. the last part is withheld, the source not being what it says
		store
			.insert_from(&path, source.clone().with_cid(Cid::raw(b"other")))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("changed while it was read");
		mock.uploads().xpect_eq(1);
		mock.open_uploads().xpect_eq(0);
		// 2. dropped with a part sent
		futures_lite::future::or(
			async {
				store.insert_from(&path, source).await.unwrap();
				panic!("the upload finished before it was dropped");
			},
			async {
				while mock.stored_parts() == 0 {
					time_ext::sleep_millis(1).await;
				}
			},
		)
		.await;
		async_ext::timeout(Duration::from_secs(10), async {
			while mock.uploads() < 2 || mock.open_uploads() > 0 {
				time_ext::sleep_millis(5).await;
			}
		})
		.await
		.unwrap();
		store.get(&path).await.unwrap().xpect_eq("first");
	}

	/// The store suite against a local S3 server (SeaweedFS's gateway on
	/// 8333, its identity `beetlocal`), path style as any endpoint is.
	#[beet_core::test(timeout_ms = 120_000)]
	#[ignore = "needs a local S3 server on 127.0.0.1:8333"]
	async fn local_s3() {
		store_test::run(
			S3Store::new("beet-local-bucket", "us-east-1")
				.with_endpoint("http://127.0.0.1:8333")
				.with_credentials(AwsCredentials::new(
					"beetlocal",
					"beetlocalsecret",
				)),
		)
		.await;
	}

	/// A store whose uri names a profile reaches its bucket as that profile
	/// of the shared credentials file, the launch's own credential left as
	/// the default, as a box reads an R2 package bucket with the pair its
	/// fetch script wrote: against a local S3 server, see [`local_s3`].
	#[beet_core::test(timeout_ms = 120_000)]
	#[ignore = "needs a local S3 server on 127.0.0.1:8333"]
	async fn local_s3_profile() {
		let dir = TempDir::new_ws().unwrap();
		let file = dir.path().join("credentials");
		fs_ext::write(
			&file,
			"[default]\naws_access_key_id = nobody\naws_secret_access_key = nothing\n\
			 [package]\naws_access_key_id = beetlocal\naws_secret_access_key = beetlocalsecret\n",
		)
		.unwrap();
		// SAFETY: this ignored case runs alone, and nothing else in it reads
		// the environment concurrently
		unsafe {
			env_ext::set_var("AWS_SHARED_CREDENTIALS_FILE", &file.to_string())
				.unwrap();
		}
		let store = S3Store::from_uri(
			&StoreUri::parse(
				"s3://beet-local-bucket?endpoint=http://127.0.0.1:8333&region=us-east-1&profile=package",
			)
			.unwrap(),
		)
		.unwrap();
		let path = fwd_path!("profile.txt");
		store
			.insert(&path, Bytes::from_static(b"read as package"))
			.await
			.unwrap();
		store
			.get(&path)
			.await
			.unwrap()
			.xpect_eq(Bytes::from_static(b"read as package"));
		store.remove(&path).await.unwrap();
	}

	/// The table suite as json files in a bucket, every write an S3
	/// conditional put, in the bucket the root entry's `test` stage provisions.
	#[beet_core::test(timeout_ms = 600_000)]
	#[ignore = "hits remote s3"]
	async fn table() {
		table_test::run_rows(
			&JsonTableStore::over(BlobStore::new(S3Store::new(
				"beet--test--table",
				"us-west-2",
			)))
			.unwrap(),
		)
		.await;
	}

	/// The table suite against a local S3 server, see [`local_s3`].
	#[beet_core::test(timeout_ms = 120_000)]
	#[ignore = "needs a local S3 server on 127.0.0.1:8333"]
	async fn local_table() {
		table_test::run(
			JsonTableStore::over(BlobStore::new(
				S3Store::new("beet-local-table", "us-east-1")
					.with_endpoint("http://127.0.0.1:8333")
					.with_credentials(AwsCredentials::new(
						"beetlocal",
						"beetlocalsecret",
					)),
			))
			.unwrap(),
		)
		.await;
	}

	#[beet_core::test]
	async fn r2_store_config() {
		// no network: verifies the R2 constructor wiring + path-style public url.
		let store = S3Store::r2("abc123", "my-bucket");
		store.region().as_deref().xpect_eq(Some("auto"));
		store
			.endpoint()
			.as_ref()
			.unwrap()
			.as_str()
			.xpect_eq("https://abc123.r2.cloudflarestorage.com");
		BlobStore::new(store.with_public(true))
			.public_url(&fwd_path!("index.html"))
			.await
			.unwrap()
			.unwrap()
			.xpect_eq(
				"https://abc123.r2.cloudflarestorage.com/my-bucket/index.html",
			);
	}

	/// A private bucket must not hand out a url it will answer with a 403, which
	/// a static-file route would redirect every visitor into.
	#[beet_core::test]
	async fn private_bucket_has_no_public_url() {
		BlobStore::new(S3Store::new("beet--test--store", "us-west-2"))
			.public_url(&fwd_path!("test-file.txt"))
			.await
			.unwrap()
			.xpect_none();
	}

	#[beet_core::test]
	#[ignore = "hits remote s3"]
	async fn s3_public_url() {
		let provider =
			S3Store::new("beet--test--store", "us-west-2").with_public(true);
		let test_key = fwd_path!("test-file.txt");
		BlobStore::new(provider)
			.public_url(&test_key)
			.await
			.unwrap()
			.unwrap()
			.xpect_eq(format!(
				"https://beet--test--store.s3.us-west-2.amazonaws.com/{test_key}"
			));
	}
}
