//! A Worker's secret bindings as a secret store.
use crate::prelude::*;
use beet_core::prelude::*;
use wasm_bindgen::JsValue;

/// A Cloudflare Worker's secret bindings as a [`SecretStore`]: a secret's
/// label is its binding, read off the invocation's [`WorkerEnv`], so a
/// `<RuntimeKey/>` in a Worker reads the binding named by its `env`. A
/// deploy binds the secret (`wrangler secret put`), and `wrangler dev`
/// takes one as `--var NAME:VALUE`.
///
/// Read-only, since a binding belongs to the Worker's deploy: every write
/// and the listing refuse. Unscoped, the bindings being flat, so
/// [`for_scope`](SecretStoreProvider::for_scope) is the same store.
#[derive(Debug, Default, Clone, Copy)]
pub struct WorkerSecretStore;

impl WorkerSecretStore {
	/// The provider id.
	pub const ID: &'static str = "worker";

	/// The binding `label`, `None` when the Worker has none, refused when
	/// it is a binding of another kind (a bucket, a namespace).
	fn read(label: &str) -> Result<Option<String>> {
		WorkerEnv::with(|env| {
			let value = js_sys::Reflect::get(env, &JsValue::from(label))
				.map_err(|_| {
					bevyhow!("cannot read the Worker binding `{label}`")
				})?;
			match (value.is_undefined(), value.as_string()) {
				(true, _) => None.xok(),
				(false, Some(value)) => Some(value).xok(),
				(false, None) => bevybail!(
					"the Worker binding `{label}` is not a secret: bind it as \
					 one (`wrangler secret put {label}`)"
				),
			}
		})
	}

	/// The refusal every write and the listing answer with.
	fn read_only<T>(verb: &str) -> SendBoxedFuture<Result<T>> {
		let err = bevyhow!(
			"a Worker's secret bindings are a read-only secret store and \
			 cannot {verb}: the Worker's deploy binds them"
		);
		Box::pin(async move { Err(err) })
	}
}

impl SecretStoreProvider for WorkerSecretStore {
	fn box_clone(&self) -> Box<dyn SecretStoreProvider> { Box::new(*self) }

	fn id(&self) -> &'static str { Self::ID }

	/// A binding is its value alone.
	fn keeps_meta(&self) -> bool { false }

	fn scope(&self) -> &SecretScope {
		static ROOT: SecretScope = SecretScope::ROOT;
		&ROOT
	}

	/// The bindings are flat, so every scope is this one.
	fn for_scope(
		&self,
		_scope: &SecretScope,
	) -> Result<Box<dyn SecretStoreProvider>> {
		Ok(self.box_clone())
	}

	/// The binding, ie `env.BEET_RUNTIME_KEY`.
	fn address(&self, secret: &SecretRef) -> SmolStr {
		format!("env.{}", secret.label()).into()
	}

	fn get(
		&self,
		secret: SecretRef,
	) -> SendBoxedFuture<Result<Option<String>>> {
		// read now, the env being the invocation's and the future crossing no
		// await
		let value = Self::read(secret.label());
		Box::pin(async move { value })
	}

	fn create(
		&self,
		_secret: SecretRef,
		_value: SmolStr,
		_meta: SecretMeta,
	) -> SendBoxedFuture<Result> {
		Self::read_only("create a secret")
	}

	fn overwrite(
		&self,
		_secret: SecretRef,
		_value: SmolStr,
		_meta: SecretMeta,
	) -> SendBoxedFuture<Result> {
		Self::read_only("overwrite a secret")
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<SecretEntry>>> {
		Self::read_only("list its secrets")
	}

	fn delete(
		&self,
		_secrets: Vec<SecretRef>,
	) -> SendBoxedFuture<Result<Vec<SecretRef>>> {
		Self::read_only("delete a secret")
	}
}
