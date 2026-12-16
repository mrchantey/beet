//! The store-selection grammar behind `--package` / `BEET_PACKAGE` and every store
//! declaration.

use crate::prelude::*;
use core::fmt;
use core::str::FromStr;

/// Which store a process reads: a value type with a grammar rather than a
/// string predicate, so selection is parsed once and every consumer asks the
/// type instead of re-matching a prefix.
///
/// Parse, display and predicates only, so it needs no store backend and no
/// features; `BlobStoreProvider::from_uri` in beet_net constructs the backend it
/// names. Every kind is TOTAL: a uri carries everything its backend needs (a
/// bucket, a table, a browser database) plus the root it starts at, so the one
/// uri is the whole answer and nothing downstream patches it. Every kind
/// answers the same two questions, [`name`](Self::name) (the backing) and
/// [`path_prefix`](Self::path_prefix) (the root within it), so no consumer
/// needs a per-kind vocabulary. The grammar round-trips through [`Display`]:
///
/// 1. `fs` / `fs:<path>`: a filesystem store, rooted at the context dir (the
///    cwd, or the dir [`rooted_at`](Self::rooted_at) pins) or at `<path>` when
///    given, relative paths resolved against the context dir. A leading `~`
///    (`fs:~`, `fs:~/<path>`) expands to the home directory at parse, so the
///    rendered uri is the absolute path.
/// 2. `memory://<name>[/<path_prefix>]`: an in-memory store, every handle on one
///    name sharing one backing for as long as any handle lives, so a store a
///    test seeds by name is the store the uri names.
/// 3. `s3://<bucket>[/<path_prefix>][?endpoint=<url>][&region=<region>][&profile=<profile>]`:
///    an S3-compatible bucket, optionally rooted at a key prefix. With an
///    `endpoint` (eg a Cloudflare R2 account endpoint) the region defaults to
///    `auto`; without one an unnamed region is the launch's (`AWS_REGION`). A
///    `profile` signs as that profile of the shared credentials file rather
///    than the launch's own credential, ie a box reading an R2 bucket with
///    the pair its fetch script wrote beside the box's AWS key.
///
///    The path prefix roots a store at one prefix of a bucket other stores
///    share.
/// 4. `dynamo://<table>[?region=<region>][&endpoint=<url>]`: a DynamoDB table,
///    the table store a declaration wanting indexed queries names, reached at
///    `endpoint` rather than AWS where one is named, ie DynamoDB Local. It holds
///    rows alone, so there is no key prefix within it, and it is never a blob
///    store.
/// 5. `local-storage://<store>[/<path_prefix>]` / `indexed-db://<db>[/<path_prefix>]`:
///    browser storage (wasm), one named store or database per uri.
/// 6. `r2://<binding>[/<path_prefix>]`: a Cloudflare R2 bucket reached through the
///    Worker's binding of that name (a Worker), not the S3-compatible API,
///    which is an `s3://<bucket>?endpoint=..` uri.
/// 7. `http://<host>[:port][/<path_prefix>]` / `https://..` / `http:[<path_prefix>]`:
///    a store published over http (a site's `<ServePackage/>`), written
///    only where its mount declares writes. The scheme-only form is origin-relative, the `fs:<path>` of
///    the web: a browser reads it against `location.origin`, a native process
///    against its canonical loopback server. A process replicates a remote
///    package store into a local store (`--replica`) rather than writing to it.
/// 8. `sqlite:<path>`: a SQLite database file, a table store or a blob store by
///    which is asked for. Relative paths resolve against the context dir and `~`
///    expands exactly as for `fs:`. The file is a whole store: there is no key
///    prefix within it.
/// 9. `at://<did>/<name>[@<version>]` / `at:space/<did>/<type>/<name>[#<branch>]`:
///    a package on a PDS ([`PackageUri`]), its public repo's release or its
///    space's branch, read through `PdsStore` and booted by the loader, with
///    `?pds=<store uri>` naming an emulated PDS laid out in another store. A
///    package is a whole store: there is no key prefix within it.
/// 10. `projection:<package uri>`: the same package compiled, read as text
///    by path (`PackageProjection`): its package record, each file, each
///    scene as compiled and as resolved, each patch its branch keeps and
///    every other record of its space, as json. Read only, and a whole store.
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// let uri = StoreUri::parse("s3://my-site/docs?region=us-east-1").unwrap();
/// uri.name().xpect_eq(Some("my-site"));
/// uri.path_prefix().unwrap().as_str().xpect_eq("docs");
/// uri.to_string().xpect_eq("s3://my-site/docs?region=us-east-1");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Reflect)]
#[reflect(Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum StoreUri {
	/// A filesystem store. `path_prefix` overrides the context dir, else the
	/// store roots at the context dir itself.
	Fs {
		/// The store root, absolute or relative to the context dir.
		path_prefix: Option<SmolPath>,
	},
	/// An in-memory store, one backing per name for as long as any handle on
	/// it lives.
	Memory {
		/// The backing name.
		name: SmolStr,
		/// The key prefix the store roots at.
		path_prefix: Option<FwdPath>,
	},
	/// An S3-compatible bucket, the store a deployed task serves from.
	S3 {
		/// The bucket name.
		name: SmolStr,
		/// The key prefix the store roots at, so one bucket holds many
		/// independently addressed roots (a per-deploy document version).
		path_prefix: Option<FwdPath>,
		/// An S3-compatible service endpoint, eg
		/// `https://<account>.r2.cloudflarestorage.com`. Selects region `auto`
		/// by default, so one binary serves identically on AWS S3 and R2.
		endpoint: Option<SmolStr>,
		/// The bucket region, resolved at construction when absent.
		region: Option<SmolStr>,
		/// The shared credentials file profile requests are signed as, else
		/// the launch's own credential.
		profile: Option<SmolStr>,
	},
	/// A DynamoDB table.
	Dynamo {
		/// The table name.
		name: SmolStr,
		/// The table region, resolved at construction when absent.
		region: Option<SmolStr>,
		/// A DynamoDB-compatible endpoint, ie DynamoDB Local's
		/// `http://localhost:8000`, else AWS.
		endpoint: Option<SmolStr>,
	},
	/// Browser `localStorage` (wasm).
	LocalStorage {
		/// The store name every key is prefixed with, so one origin holds many
		/// stores.
		name: SmolStr,
		/// The key prefix the store roots at.
		path_prefix: Option<FwdPath>,
	},
	/// Browser IndexedDB (wasm).
	IndexedDb {
		/// The database name, one database per store.
		name: SmolStr,
		/// The key prefix the store roots at.
		path_prefix: Option<FwdPath>,
	},
	/// A Cloudflare R2 bucket through a Worker's binding.
	R2 {
		/// The binding name, as declared in the Worker's `wrangler.toml`.
		name: SmolStr,
		/// The key prefix the store roots at.
		path_prefix: Option<FwdPath>,
	},
	/// A store published over http, read-only.
	Http {
		/// The origin it is served from, ie `https://beetmania.beet.org`; `None` for the
		/// page's own origin in a browser, the canonical loopback server
		/// natively.
		origin: Option<SmolStr>,
		/// The url path prefix the store roots at.
		path_prefix: Option<FwdPath>,
	},
	/// A SQLite database file, a whole store with no key prefix.
	Sqlite {
		/// The database file, absolute or relative to the context dir.
		path: SmolPath,
	},
	/// A package on a PDS, a whole store with no key prefix.
	Atproto(PackageUri),
	/// A package on a PDS read as text by path, read only, a whole store.
	Projection(PackageUri),
}

impl Default for StoreUri {
	fn default() -> Self { Self::Fs { path_prefix: None } }
}

/// The scheme of every scoped kind, ie `s3` in `s3://<bucket>`.
const MEMORY_SCHEME: &str = "memory";
const S3_SCHEME: &str = "s3";
const DYNAMO_SCHEME: &str = "dynamo";
const LOCAL_STORAGE_SCHEME: &str = "local-storage";
const INDEXED_DB_SCHEME: &str = "indexed-db";
const R2_SCHEME: &str = "r2";
const HTTP_SCHEME: &str = "http";
const HTTPS_SCHEME: &str = "https";
/// The prefix of a projection, before the package uri it projects.
const PROJECTION_PREFIX: &str = "projection:";

impl StoreUri {
	/// Parse a store uri, erroring with the supported list on an unknown kind.
	pub fn parse(value: &str) -> Result<Self> {
		let value = value.trim();
		// before the scoped kinds, since `projection:at://` holds one
		if let Some(package) = value.strip_prefix(PROJECTION_PREFIX) {
			return PackageUri::parse(package)?.xmap(Self::Projection).xok();
		}
		// before the scoped kinds, since `at://` reads as one
		if PackageUri::is_package_uri(value) {
			return PackageUri::parse(value)?.xmap(Self::Atproto).xok();
		}
		if let Some((scheme, rest)) = value.split_once("://") {
			return Self::parse_scoped(scheme, rest);
		}
		// `fs:` and `fs:.` are the context dir itself, ie a bare `fs`
		if let Some(path) = value.strip_prefix("fs:") {
			return Self::Fs {
				path_prefix: Self::expand_home(path.trim())?
					.xmap(SmolPath::new)
					.xmap(non_empty),
			}
			.xok();
		}
		// a database file is named or nothing: `sqlite:` alone is an error
		if let Some(path) = value.strip_prefix("sqlite:") {
			let path = Self::expand_home(path.trim())?.xmap(SmolPath::new);
			if path.as_str().is_empty() {
				bevybail!("store `sqlite:` is missing a database path");
			}
			return Self::Sqlite { path }.xok();
		}
		// `http:` and `http:/` are the origin itself, ie a bare `http`, and
		// the path is a url's, rooted at that origin
		if let Some(path) = value.strip_prefix("http:") {
			return Self::Http {
				origin: None,
				path_prefix: match path.trim() {
					"" => None,
					path => Url::parse(path)?.fwd_path()?.xmap(non_empty),
				},
			}
			.xok();
		}
		match value {
			"fs" => Self::Fs { path_prefix: None },
			"http" => Self::Http {
				origin: None,
				path_prefix: None,
			},
			other => bevybail!(
				"unknown store `{other}`, supported kinds: fs, fs:<path>, \
				memory://<name>[/<path_prefix>], \
				s3://<bucket>[/<path_prefix>][?endpoint=..][&region=..], \
				dynamo://<table>[?region=..], \
				local-storage://<store>[/<path_prefix>] (wasm), \
				indexed-db://<db>[/<path_prefix>] (wasm), \
				r2://<binding>[/<path_prefix>] (cloudflare worker), \
				http://<host>[/<path_prefix>], https://.., http:<path_prefix>, \
				sqlite:<path>, at://<did>/<name>, at:space/<did>/<type>/<name>, \
				projection:<package uri>"
			),
		}
		.xok()
	}

	/// Expand a leading `~` (exactly `~`, or `~/..`) to [`fs_ext::home_dir`],
	/// so a uri never spells a user's home; any other `~foo` is a literal
	/// segment. A no_std target has no home, so `~` is an error there.
	fn expand_home(path: &str) -> Result<SmolStr> {
		let rest = match path {
			"~" => "",
			path if path.starts_with("~/") => &path[1..],
			path => return SmolStr::new(path).xok(),
		};
		cfg_if! {
			if #[cfg(feature = "std")] {
				let home = fs_ext::home_dir()?;
				SmolStr::from(format!("{}{rest}", home.to_string_lossy())).xok()
			} else {
				let _ = rest;
				bevybail!("`~` in `fs:{path}` needs a home directory, which this target has none of")
			}
		}
	}

	/// The http store `url` names: its authority is the origin (absent, the
	/// page's own) and its path the prefix. How a page spells the package store its
	/// browser process reads, `<Wasm package="/package"/>`.
	///
	/// # Errors
	/// Errors when the url's path climbs out of its origin.
	pub fn http(url: &Url) -> Result<Self> {
		Self::Http {
			origin: url.authority().map(|authority| {
				let scheme = match url.scheme() {
					Scheme::None => HTTP_SCHEME,
					Scheme::Https => HTTPS_SCHEME,
					_ => HTTP_SCHEME,
				};
				format!("{scheme}://{authority}").into()
			}),
			path_prefix: url.fwd_path()?.xmap(non_empty),
		}
		.xok()
	}

	/// Parse a `<scheme>://<name>[/<path_prefix>][?<params>]` uri, the shape every
	/// self-rooted kind shares.
	fn parse_scoped(scheme: &str, rest: &str) -> Result<Self> {
		match scheme {
			MEMORY_SCHEME => {
				let tail = ScopedTail::parse(scheme, rest, &[])?;
				Self::Memory {
					name: tail.name,
					path_prefix: tail.path_prefix,
				}
			}
			S3_SCHEME => {
				let tail = ScopedTail::parse(scheme, rest, &[
					"endpoint", "region", "profile",
				])?;
				Self::S3 {
					endpoint: tail.param("endpoint"),
					region: tail.param("region"),
					profile: tail.param("profile"),
					name: tail.name,
					path_prefix: tail.path_prefix,
				}
			}
			DYNAMO_SCHEME => {
				let tail =
					ScopedTail::parse(scheme, rest, &["region", "endpoint"])?;
				if let Some(path_prefix) = &tail.path_prefix {
					bevybail!(
						"store `{scheme}://{rest}` roots a table at \
						 `{path_prefix}`: a table holds rows, which have no \
						 key prefix"
					);
				}
				Self::Dynamo {
					region: tail.param("region"),
					endpoint: tail.param("endpoint"),
					name: tail.name,
				}
			}
			LOCAL_STORAGE_SCHEME => {
				let tail = ScopedTail::parse(scheme, rest, &[])?;
				Self::LocalStorage {
					name: tail.name,
					path_prefix: tail.path_prefix,
				}
			}
			INDEXED_DB_SCHEME => {
				let tail = ScopedTail::parse(scheme, rest, &[])?;
				Self::IndexedDb {
					name: tail.name,
					path_prefix: tail.path_prefix,
				}
			}
			R2_SCHEME => {
				let tail = ScopedTail::parse(scheme, rest, &[])?;
				Self::R2 {
					name: tail.name,
					path_prefix: tail.path_prefix,
				}
			}
			HTTP_SCHEME | HTTPS_SCHEME => {
				let tail = ScopedTail::parse(scheme, rest, &[])?;
				Self::Http {
					origin: Some(format!("{scheme}://{}", tail.name).into()),
					path_prefix: tail.path_prefix,
				}
			}
			other => bevybail!(
				"unknown store scheme `{other}://`, supported: memory, s3, \
				dynamo, local-storage, indexed-db, r2, http, https"
			),
		}
		.xok()
	}

	/// The backing this uri names: a memory backing, a bucket, a table, a
	/// browser database, a Worker binding, an http origin, a database file.
	/// `None` for a filesystem store, whose root is its
	/// [`path_prefix`](Self::path_prefix), and for an origin-relative http
	/// store, whose origin is the context's.
	pub fn name(&self) -> Option<&str> {
		match self {
			Self::Fs { .. } => None,
			Self::Memory { name, .. }
			| Self::S3 { name, .. }
			| Self::Dynamo { name, .. }
			| Self::LocalStorage { name, .. }
			| Self::IndexedDb { name, .. }
			| Self::R2 { name, .. } => Some(name.as_str()),
			Self::Http { origin, .. } => origin.as_deref(),
			Self::Sqlite { path } => Some(path.as_str()),
			Self::Atproto(package) | Self::Projection(package) => {
				Some(package.name.as_str())
			}
		}
	}

	/// The root within the backing, the prefix every key resolves under: a
	/// filesystem path for `fs` (absolute, or relative to the context dir), a
	/// key prefix for every other kind, `None` for a whole-store kind
	/// (`dynamo:`, `sqlite:`).
	pub fn path_prefix(&self) -> Option<&SmolPath> {
		match self {
			Self::Fs { path_prefix } => path_prefix.as_ref(),
			Self::Memory { path_prefix, .. }
			| Self::S3 { path_prefix, .. }
			| Self::LocalStorage { path_prefix, .. }
			| Self::IndexedDb { path_prefix, .. }
			| Self::R2 { path_prefix, .. }
			| Self::Http { path_prefix, .. } => path_prefix.as_deref(),
			// a table, a database file or a package is a whole store
			Self::Dynamo { .. }
			| Self::Sqlite { .. }
			| Self::Atproto(_)
			| Self::Projection(_) => None,
		}
	}

	/// The key prefix of a keyed kind, `None` for a filesystem or whole store
	/// or one with no prefix: the [`path_prefix`](Self::path_prefix) every
	/// kind but `fs` holds as a [`FwdPath`].
	pub fn key_prefix(&self) -> Option<&FwdPath> {
		match self {
			Self::Memory { path_prefix, .. }
			| Self::S3 { path_prefix, .. }
			| Self::LocalStorage { path_prefix, .. }
			| Self::IndexedDb { path_prefix, .. }
			| Self::R2 { path_prefix, .. }
			| Self::Http { path_prefix, .. } => path_prefix.as_ref(),
			Self::Fs { .. }
			| Self::Dynamo { .. }
			| Self::Sqlite { .. }
			| Self::Atproto(_)
			| Self::Projection(_) => None,
		}
	}

	/// Whether this store roots itself (a named memory store, a bucket, a table,
	/// browser storage or an http origin), needing no local directory or
	/// filesystem walk. For these an entry name addresses the document *within*
	/// the store and there is no live-reload watch dir.
	pub fn is_self_rooted(&self) -> bool { !matches!(self, Self::Fs { .. }) }

	/// Whether this store is read through the network rather than owned by the
	/// process: a process on such a package store keeps its edits in a replica
	/// (`--replica`) rather than writing back.
	pub fn is_remote(&self) -> bool {
		match self {
			Self::Http { .. } => true,
			Self::Atproto(package) | Self::Projection(package) => {
				package.pds.is_none()
			}
			_ => false,
		}
	}

	/// The key under which a browser holding a replica of this store mirrors
	/// its edited state: set by the replica's first edit and cleared with its
	/// last, read by the origin's service worker before any runtime has
	/// booted, so a returning editor's page is rendered from their replica and
	/// a first visitor's comes from the network. Also the name of the channel
	/// the replica announces each change on. Every side spells the store as the launch does (`--package`), so
	/// they agree by construction.
	pub fn replica_mark(&self) -> String { format!("beet:replica:{self}") }

	/// Where a replica whose local half is this store keeps what it reads from
	/// its upstream, read when the upstream cannot be reached: a browser
	/// database's sibling, `<name>-upstream` under the same prefix. Every
	/// other kind keeps no cache.
	pub fn replica_cache(&self) -> Option<Self> {
		match self {
			Self::IndexedDb { name, path_prefix } => Some(Self::IndexedDb {
				name: format!("{name}-upstream").into(),
				path_prefix: path_prefix.clone(),
			}),
			_ => None,
		}
	}

	/// This store rooted at `subfolder` below its current root, the uri form of
	/// `BlobStore::with_subfolder`: every kind nests `subfolder` under its path
	/// prefix, which as a [`FwdPath`] cannot climb above it. A whole-store kind
	/// (`dynamo:`, `sqlite:`, a package) has no prefix to nest under and is
	/// returned as is.
	pub fn with_subfolder(&self, subfolder: impl Into<FwdPath>) -> Self {
		let subfolder = subfolder.into();
		let nest = |path_prefix: &Option<FwdPath>| -> Option<FwdPath> {
			match path_prefix {
				Some(path_prefix) => path_prefix.join(&subfolder),
				None => subfolder.clone(),
			}
			.xmap(non_empty)
		};
		match self {
			Self::Fs { path_prefix } => Self::Fs {
				path_prefix: match path_prefix {
					Some(path_prefix) => path_prefix.join(&subfolder),
					None => subfolder.clone().into_smol_path(),
				}
				.xmap(non_empty),
			},
			Self::Memory { name, path_prefix } => Self::Memory {
				name: name.clone(),
				path_prefix: nest(path_prefix),
			},
			Self::S3 {
				name,
				path_prefix,
				endpoint,
				region,
				profile,
			} => Self::S3 {
				name: name.clone(),
				path_prefix: nest(path_prefix),
				endpoint: endpoint.clone(),
				region: region.clone(),
				profile: profile.clone(),
			},
			Self::LocalStorage { name, path_prefix } => Self::LocalStorage {
				name: name.clone(),
				path_prefix: nest(path_prefix),
			},
			Self::IndexedDb { name, path_prefix } => Self::IndexedDb {
				name: name.clone(),
				path_prefix: nest(path_prefix),
			},
			Self::R2 { name, path_prefix } => Self::R2 {
				name: name.clone(),
				path_prefix: nest(path_prefix),
			},
			Self::Http {
				origin,
				path_prefix,
			} => Self::Http {
				origin: origin.clone(),
				path_prefix: nest(path_prefix),
			},
			Self::Dynamo { .. }
			| Self::Sqlite { .. }
			| Self::Atproto(_)
			| Self::Projection(_) => self.clone(),
		}
	}

	/// This uri with its filesystem root pinned to `dir`: a bare `fs` roots at
	/// `dir`, a relative `fs:<path>` or `sqlite:<path>` at `<path>` under it,
	/// an absolute one stands alone, and every self-rooted kind is untouched.
	/// The entry resolver calls this with the resolved entry directory, so a
	/// `--package=fs` means "the entry's own directory" rather than the cwd.
	pub fn rooted_at(&self, dir: &AbsPath) -> Self {
		let under_dir = |path: &SmolPath| match path.is_absolute() {
			true => path.clone(),
			false => dir.join(path).into_smol_path(),
		};
		match self {
			Self::Fs { path_prefix: None } => Self::Fs {
				path_prefix: Some(dir.as_smol_path().clone()),
			},
			Self::Fs {
				path_prefix: Some(path_prefix),
			} => Self::Fs {
				path_prefix: Some(under_dir(path_prefix)),
			},
			Self::Sqlite { path } => Self::Sqlite {
				path: under_dir(path),
			},
			Self::Atproto(package) => Self::Atproto(package.rooted_at(dir)),
			Self::Projection(package) => {
				Self::Projection(package.rooted_at(dir))
			}
			other => other.clone(),
		}
	}
}

/// An empty path prefix is no root at all, so `fs:.` is `fs` and `s3://b/` is
/// `s3://b`, and the rendered uri parses back into the same value.
fn non_empty<T: AsRef<str>>(path: T) -> Option<T> {
	(!path.as_ref().is_empty()).then_some(path)
}

/// The parsed `<name>[/<path_prefix>][?<key>=<value>[&..]]` tail of a scoped
/// uri.
struct ScopedTail {
	name: SmolStr,
	path_prefix: Option<FwdPath>,
	params: Vec<(SmolStr, SmolStr)>,
}

impl ScopedTail {
	/// Parse `rest`, accepting only the query `params` the kind declares. The
	/// name is the first segment; everything after the first `/` is the key
	/// the store roots at, a [`FwdPath`] so `s3://b/p` and `s3://b/p/` are the
	/// one value.
	fn parse(scheme: &str, rest: &str, allowed: &[&str]) -> Result<Self> {
		let (locator, query) = rest.split_once('?').unwrap_or((rest, ""));
		let (name, path_prefix) = match locator.split_once('/') {
			Some((name, prefix)) => {
				(name, FwdPath::new(prefix)?.xmap(non_empty))
			}
			None => (locator, None),
		};
		if name.is_empty() {
			bevybail!("store `{scheme}://` is missing a name");
		}
		let mut params = Vec::new();
		for pair in query.split('&').filter(|pair| !pair.is_empty()) {
			match pair.split_once('=') {
				Some((key, value)) if allowed.contains(&key) => {
					params.push((key.into(), value.into()));
				}
				_ => bevybail!(
					"unknown {scheme} store query param `{pair}`, supported: {}",
					match allowed.is_empty() {
						true => "none".to_string(),
						false => allowed.join(", "),
					}
				),
			}
		}
		Self {
			name: name.into(),
			path_prefix,
			params,
		}
		.xok()
	}

	/// The value of query param `key`, if given.
	fn param(&self, key: &str) -> Option<SmolStr> {
		self.params
			.iter()
			.find(|(name, _)| name == key)
			.map(|(_, value)| value.clone())
	}
}

impl FromStr for StoreUri {
	type Err = BevyError;
	fn from_str(value: &str) -> Result<Self> { Self::parse(value) }
}

impl fmt::Display for StoreUri {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Fs { path_prefix: None } => write!(f, "fs"),
			Self::Fs {
				path_prefix: Some(path_prefix),
			} => write!(f, "fs:{path_prefix}"),
			Self::Memory { name, path_prefix } => {
				fmt_scoped(f, MEMORY_SCHEME, name, path_prefix, &[])
			}
			Self::S3 {
				name,
				path_prefix,
				endpoint,
				region,
				profile,
			} => fmt_scoped(f, S3_SCHEME, name, path_prefix, &[
				("endpoint", endpoint),
				("region", region),
				("profile", profile),
			]),
			Self::Dynamo {
				name,
				region,
				endpoint,
			} => fmt_scoped(f, DYNAMO_SCHEME, name, &None, &[
				("region", region),
				("endpoint", endpoint),
			]),
			Self::LocalStorage { name, path_prefix } => {
				fmt_scoped(f, LOCAL_STORAGE_SCHEME, name, path_prefix, &[])
			}
			Self::IndexedDb { name, path_prefix } => {
				fmt_scoped(f, INDEXED_DB_SCHEME, name, path_prefix, &[])
			}
			Self::R2 { name, path_prefix } => {
				fmt_scoped(f, R2_SCHEME, name, path_prefix, &[])
			}
			// an origin carries its own scheme, `https://beetmania.beet.org`
			Self::Http {
				origin: Some(origin),
				path_prefix,
			} => match path_prefix {
				Some(path_prefix) => write!(f, "{origin}/{path_prefix}"),
				None => write!(f, "{origin}"),
			},
			Self::Http {
				origin: None,
				path_prefix,
			} => match path_prefix {
				Some(path_prefix) => write!(f, "http:{path_prefix}"),
				None => write!(f, "http"),
			},
			Self::Sqlite { path } => write!(f, "sqlite:{path}"),
			Self::Atproto(package) => write!(f, "{package}"),
			Self::Projection(package) => {
				write!(f, "{PROJECTION_PREFIX}{package}")
			}
		}
	}
}

/// Render `<scheme>://<name>[/<path_prefix>][?<key>=<value>[&..]]`, the query
/// separator `?` for the first present param and `&` after, so the rendered
/// uri parses back into the same value.
fn fmt_scoped(
	f: &mut fmt::Formatter<'_>,
	scheme: &str,
	name: &str,
	path_prefix: &Option<FwdPath>,
	params: &[(&str, &Option<SmolStr>)],
) -> fmt::Result {
	write!(f, "{scheme}://{name}")?;
	if let Some(path_prefix) = path_prefix {
		write!(f, "/{path_prefix}")?;
	}
	let mut sep = '?';
	for (key, value) in params {
		if let Some(value) = value {
			write!(f, "{sep}{key}={value}")?;
			sep = '&';
		}
	}
	Ok(())
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// Every kind parses and renders back to the exact text it parsed from.
	#[crate::test]
	fn round_trips() {
		for uri in [
			"fs",
			"fs:../site",
			"fs:/abs/site",
			"s3://my-site/01a084cb-6e31-7a53-92ae-67c282615871",
			"s3://my-site/versions/2?region=us-east-1",
			"memory://fixtures",
			"memory://fixtures/docs",
			"local-storage://beet",
			"local-storage://beet/analytics",
			"indexed-db://beet",
			"indexed-db://beet-site--dev--analytics/v1",
			"dynamo://beet-site--prod--analytics",
			"dynamo://beet-site--prod--analytics?region=us-west-2",
			"dynamo://beet-site--local--events?region=us-west-2&endpoint=http://localhost:8000",
			"r2://SITE_BUCKET",
			"r2://SITE_BUCKET/v1",
			"s3://my-bucket",
			"s3://my-bucket?region=us-east-1",
			"s3://my-bucket?endpoint=https://acc.r2.cloudflarestorage.com",
			"s3://my-bucket?endpoint=https://acc.r2.cloudflarestorage.com&region=auto",
			"s3://my-bucket?endpoint=https://acc.r2.cloudflarestorage.com&region=auto&profile=package",
			"http",
			"http:package",
			"http:examples/wasm",
			"http://127.0.0.1:8337/package",
			"https://beetmania.beet.org",
			"https://beetmania.beet.org/package",
			"sqlite:data.db",
			"sqlite:../index/data.db",
			"sqlite:/var/lib/beet/data.db",
		] {
			StoreUri::parse(uri).unwrap().to_string().xpect_eq(uri);
		}
	}

	#[crate::test]
	fn parses_fields() {
		StoreUri::parse("fs")
			.unwrap()
			.xpect_eq(StoreUri::Fs { path_prefix: None });
		StoreUri::parse("fs:site").unwrap().xpect_eq(StoreUri::Fs {
			path_prefix: Some("site".into()),
		});
		StoreUri::parse("s3://b?endpoint=http://e&region=r&profile=p")
			.unwrap()
			.xpect_eq(StoreUri::S3 {
				name: "b".into(),
				path_prefix: None,
				endpoint: Some("http://e".into()),
				region: Some("r".into()),
				profile: Some("p".into()),
			});
		StoreUri::parse("dynamo://t?region=r&endpoint=http://e")
			.unwrap()
			.xpect_eq(StoreUri::Dynamo {
				name: "t".into(),
				region: Some("r".into()),
				endpoint: Some("http://e".into()),
			});
		StoreUri::parse("dynamo://t/p")
			.unwrap_err()
			.to_string()
			.xpect_contains("no key prefix");
		StoreUri::parse("indexed-db://d/p").unwrap().xpect_eq(
			StoreUri::IndexedDb {
				name: "d".into(),
				path_prefix: Some(fwd_path!("p")),
			},
		);
		StoreUri::parse("local-storage://s").unwrap().xpect_eq(
			StoreUri::LocalStorage {
				name: "s".into(),
				path_prefix: None,
			},
		);
		StoreUri::parse("memory://m/p")
			.unwrap()
			.xpect_eq(StoreUri::Memory {
				name: "m".into(),
				path_prefix: Some(fwd_path!("p")),
			});
		StoreUri::parse("r2://SITE_BUCKET/p")
			.unwrap()
			.xpect_eq(StoreUri::R2 {
				name: "SITE_BUCKET".into(),
				path_prefix: Some(fwd_path!("p")),
			});
		StoreUri::parse("https://beetmania.beet.org/package")
			.unwrap()
			.xpect_eq(StoreUri::Http {
				origin: Some("https://beetmania.beet.org".into()),
				path_prefix: Some(fwd_path!("package")),
			});
		// the origin-relative spellings all root at the page's own origin
		for uri in ["http", "http:", "http:/"] {
			StoreUri::parse(uri).unwrap().xpect_eq(StoreUri::Http {
				origin: None,
				path_prefix: None,
			});
		}
		StoreUri::parse("http:/package")
			.unwrap()
			.xpect_eq(StoreUri::Http {
				origin: None,
				path_prefix: Some(fwd_path!("package")),
			});
		StoreUri::parse("sqlite:data.db")
			.unwrap()
			.xpect_eq(StoreUri::Sqlite {
				path: "data.db".into(),
			});
	}

	/// A leading `~` is the home directory, expanded at parse so the rendered
	/// uri is absolute; `~foo` is a literal dir name.
	#[cfg(not(target_arch = "wasm32"))]
	#[crate::test]
	fn expands_home_in_fs_paths() {
		let home = env_ext::var("HOME").unwrap();
		StoreUri::parse("fs:~/site")
			.unwrap()
			.to_string()
			.xpect_eq(format!("fs:{home}/site"));
		StoreUri::parse("fs:~")
			.unwrap()
			.to_string()
			.xpect_eq(format!("fs:{home}"));
		StoreUri::parse("fs:~foo")
			.unwrap()
			.to_string()
			.xpect_eq("fs:~foo");
		StoreUri::parse("sqlite:~/data.db")
			.unwrap()
			.to_string()
			.xpect_eq(format!("sqlite:{home}/data.db"));
	}

	/// A page names its package store as a url: an authority is the origin, a bare
	/// path the page's own.
	#[crate::test]
	fn http_from_url() {
		StoreUri::http(&Url::coerce("/examples/wasm"))
			.unwrap()
			.to_string()
			.xpect_eq("http:examples/wasm");
		StoreUri::http(&Url::coerce("https://beetmania.beet.org/package/"))
			.unwrap()
			.to_string()
			.xpect_eq("https://beetmania.beet.org/package");
		StoreUri::http(&Url::coerce("/"))
			.unwrap()
			.to_string()
			.xpect_eq("http");
	}

	/// Every kind answers `name()`/`path_prefix()` uniformly: a filesystem
	/// store has no name and its root is its path prefix, every other kind
	/// names its backing and roots at a key prefix.
	#[crate::test]
	fn name_and_path_prefix() {
		let parts = |uri: &str| {
			let uri = StoreUri::parse(uri).unwrap();
			(
				uri.name().map(|name| name.to_string()),
				uri.path_prefix().map(|prefix| prefix.to_string()),
			)
		};
		parts("fs").xpect_eq((None, None));
		parts("fs:../site").xpect_eq((None, Some("../site".into())));
		parts("fs:/abs/site").xpect_eq((None, Some("/abs/site".into())));
		parts("memory://m").xpect_eq((Some("m".into()), None));
		parts("s3://b/p?region=r")
			.xpect_eq((Some("b".into()), Some("p".into())));
		parts("dynamo://t?region=r").xpect_eq((Some("t".into()), None));
		parts("local-storage://s/p")
			.xpect_eq((Some("s".into()), Some("p".into())));
		parts("indexed-db://d").xpect_eq((Some("d".into()), None));
		parts("r2://B/p").xpect_eq((Some("B".into()), Some("p".into())));
		parts("https://beetmania.beet.org/package").xpect_eq((
			Some("https://beetmania.beet.org".into()),
			Some("package".into()),
		));
		parts("http:package").xpect_eq((None, Some("package".into())));
		// a database file is the backing and a whole store
		parts("sqlite:data.db").xpect_eq((Some("data.db".into()), None));
	}

	/// A scoped path prefix is a [`FwdPath`]: the text is cleaned, and one
	/// rooted or climbing above the backing is refused. A filesystem prefix
	/// keeps its text, root and `..` included.
	#[crate::test]
	fn path_prefixes_are_keys() {
		let prefix = |uri: &str| {
			StoreUri::parse(uri)
				.unwrap()
				.path_prefix()
				.map(|prefix| prefix.to_string())
		};
		prefix("s3://b/p/").xpect_eq(Some("p".into()));
		prefix("s3://b/./p/../q").xpect_eq(Some("q".into()));
		StoreUri::parse("s3://b//p").unwrap_err();
		StoreUri::parse("s3://b/../p").unwrap_err();
		prefix("s3://b/").xpect_none();
		prefix("memory://m/.").xpect_none();
		prefix("fs:.").xpect_none();
		prefix("fs:./a//b/").xpect_eq(Some("a/b".into()));
		prefix("fs:../a").xpect_eq(Some("../a".into()));
	}

	/// Only a filesystem store needs its context dir; a named memory store, a
	/// bucket, a table, browser storage and a Worker binding root themselves.
	#[crate::test]
	fn self_rooted_kinds() {
		for uri in [
			"memory://m",
			"s3://b",
			"dynamo://t",
			"local-storage://s",
			"indexed-db://d",
			"r2://B",
			"http:package",
			"https://beetmania.beet.org/package",
			"sqlite:data.db",
		] {
			StoreUri::parse(uri).unwrap().is_self_rooted().xpect_true();
		}
		for uri in ["fs", "fs:site"] {
			StoreUri::parse(uri).unwrap().is_self_rooted().xpect_false();
		}
		// only the http kinds are remote
		StoreUri::parse("http:package")
			.unwrap()
			.is_remote()
			.xpect_true();
		StoreUri::parse("s3://b").unwrap().is_remote().xpect_false();
	}

	#[crate::test]
	fn rejects_malformed() {
		StoreUri::parse("nope")
			.unwrap_err()
			.to_string()
			.xpect_contains("unknown store");
		// a memory store is always named
		StoreUri::parse("memory")
			.unwrap_err()
			.to_string()
			.xpect_contains("memory://<name>");
		StoreUri::parse("memory://")
			.unwrap_err()
			.to_string()
			.xpect_contains("missing a name");
		StoreUri::parse("nope://x")
			.unwrap_err()
			.to_string()
			.xpect_contains("unknown store scheme");
		StoreUri::parse("s3://")
			.unwrap_err()
			.to_string()
			.xpect_contains("missing a name");
		StoreUri::parse("indexed-db://")
			.unwrap_err()
			.to_string()
			.xpect_contains("missing a name");
		StoreUri::parse("s3://b?nope=1")
			.unwrap_err()
			.to_string()
			.xpect_contains("unknown s3 store query param");
		// a kind with no params refuses every one
		StoreUri::parse("indexed-db://d?region=r")
			.unwrap_err()
			.to_string()
			.xpect_contains("supported: none");
		// a database file is always named
		StoreUri::parse("sqlite:")
			.unwrap_err()
			.to_string()
			.xpect_contains("missing a database path");
	}

	/// A subfolder nests below whatever root the uri already has, uniformly
	/// across every kind.
	#[crate::test]
	fn with_subfolder_nests_below_the_root() {
		let nested = |uri: &str, subfolder: &str| {
			StoreUri::parse(uri)
				.unwrap()
				.with_subfolder(FwdPath::new(subfolder).unwrap())
				.to_string()
		};
		nested("memory://m", "v1").xpect_eq("memory://m/v1");
		nested("s3://site", "v1").xpect_eq("s3://site/v1");
		nested("s3://site/docs?region=us-east-1", "v1")
			.xpect_eq("s3://site/docs/v1?region=us-east-1");
		nested("s3://site", "").xpect_eq("s3://site");
		nested("fs", "v1").xpect_eq("fs:v1");
		nested("fs:../site", "v1").xpect_eq("fs:../site/v1");
		nested("fs:/srv", "v1").xpect_eq("fs:/srv/v1");
		nested("indexed-db://d", "analytics")
			.xpect_eq("indexed-db://d/analytics");
		nested("local-storage://s/a", "b").xpect_eq("local-storage://s/a/b");
		nested("r2://B", "v1").xpect_eq("r2://B/v1");
		nested("http", "package").xpect_eq("http:package");
		nested("https://beetmania.beet.org/package", "v1")
			.xpect_eq("https://beetmania.beet.org/package/v1");
		// a whole store has no prefix to nest under
		nested("dynamo://t?region=r", "v1").xpect_eq("dynamo://t?region=r");
		nested("sqlite:data.db", "v1").xpect_eq("sqlite:data.db");
	}

	/// Pinning a context dir resolves the filesystem kinds and leaves every
	/// self-rooted kind alone.
	#[crate::test]
	fn rooted_at_pins_the_filesystem_root() {
		let dir = AbsPath::new_unchecked("/srv");
		let rooted = |uri: &str| {
			StoreUri::parse(uri).unwrap().rooted_at(&dir).to_string()
		};
		rooted("fs").xpect_eq("fs:/srv");
		rooted("fs:site").xpect_eq("fs:/srv/site");
		rooted("fs:../other").xpect_eq("fs:/other");
		rooted("fs:/data").xpect_eq("fs:/data");
		rooted("sqlite:data.db").xpect_eq("sqlite:/srv/data.db");
		rooted("sqlite:/var/data.db").xpect_eq("sqlite:/var/data.db");
		rooted("s3://b").xpect_eq("s3://b");
		rooted("memory://m").xpect_eq("memory://m");
		rooted("r2://B/p").xpect_eq("r2://B/p");
		rooted("http:package").xpect_eq("http:package");
	}
}
