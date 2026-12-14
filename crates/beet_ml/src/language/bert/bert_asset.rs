use crate::language::bert::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use burn::tensor::Device;
use burn::tensor::Tensor;
use burn_store::ModuleSnapshot;
use burn_store::PyTorchToBurnAdapter;
use burn_store::SafetensorsStore;
use tokenizers::Tokenizer;

/// A loaded bert encoder + tokenizer bundled as a bevy [`Asset`].
///
/// Read from a store by [`Bert::load`], the folder holding
/// [`Bert::CONFIG`], [`Bert::WEIGHTS`] and [`Bert::TOKENIZER`], or built by
/// [`Bert::from_bytes`] from bytes already on hand. A scene loads one into a
/// reserved handle through [`StoreAsset`] with [`Bert::loader`]; a store is
/// seeded once from HuggingFace by [`Bert::seed`].
///
/// The burn backend is configurable via cargo features, see
/// [`default_device`].
#[derive(Asset, TypePath)]
pub struct Bert {
	/// User-facing options (eg `normalize_embeddings`).
	pub config: BertConfig,
	/// The encoder.
	pub model: BertModel,
	/// The tokenizer, padded for batch encoding.
	pub tokenizer: Tokenizer,
	/// Device the model lives on.
	pub device: Device,
}

impl Bert {
	/// The HuggingFace model config, in a model's folder.
	pub const CONFIG: &str = "config.json";
	/// The safetensors weights, in a model's folder.
	pub const WEIGHTS: &str = "model.safetensors";
	/// The tokenizer, in a model's folder.
	pub const TOKENIZER: &str = "tokenizer.json";

	/// Read the model at the root of `store` onto the [`default_device`].
	pub async fn load(store: &BlobStore, config: BertConfig) -> Result<Self> {
		let read = async |file: &str| -> Result<Vec<u8>> {
			let path = FwdPath::new(file)?;
			match store.exists(&path).await? {
				true => store.get(&path).await?.to_vec().xok(),
				false => bevybail!(
					"no `{file}` in {}: seed the model into it once with `Bert::seed`",
					store.describe()
				),
			}
		};
		let model_config_bytes = read(Self::CONFIG).await?;
		let weights_bytes = read(Self::WEIGHTS).await?;
		let tokenizer_bytes = read(Self::TOKENIZER).await?;
		Self::from_bytes(
			config,
			default_device().await?,
			&model_config_bytes,
			weights_bytes,
			&tokenizer_bytes,
		)
	}

	/// A [`StoreAsset`] load of the model in `folder` of the store, under the
	/// default [`BertConfig`]. Local, since [`StoreAsset`] loads in a local task.
	pub fn loader(
		folder: impl Into<SmolStr>,
	) -> impl 'static
	+ Send
	+ Sync
	+ FnOnce(BlobStore) -> LocalBoxedFuture<'static, Result<Self>> {
		let folder = folder.into();
		move |store: BlobStore| {
			Box::pin(async move {
				let store =
					store.with_subfolder(FwdPath::new(folder.as_str())?);
				Self::load(&store, BertConfig::default()).await
			})
		}
	}

	/// Download the model `source` names from HuggingFace into the root of
	/// `store`, the one-shot seed a package's model folder starts from;
	/// [`Bert::load`] reads it from there ever after.
	pub async fn seed(store: &BlobStore, source: &BertSourceConfig) -> Result {
		for file in [Self::CONFIG, Self::WEIGHTS, Self::TOKENIZER] {
			let url = format!("{}{file}", source.base_url);
			info!("seeding {file} from {url}");
			let bytes = Request::get(url)
				.send()
				.await?
				.into_result()
				.await?
				.bytes_vec()
				.await?;
			store.insert(&FwdPath::new(file)?, bytes).await?;
		}
		Ok(())
	}

	/// Construct a [`Bert`] on `device` from pre-loaded bytes.
	///
	/// * `model_config_bytes` — the HuggingFace `config.json` payload
	/// * `weights_bytes` — the safetensors-encoded weights
	/// * `tokenizer_bytes` — the tokenizer.json payload
	pub fn from_bytes(
		config: BertConfig,
		device: Device,
		model_config_bytes: &[u8],
		weights_bytes: Vec<u8>,
		tokenizer_bytes: &[u8],
	) -> Result<Self> {
		let model_config: BertModelConfig =
			json_ext::from_slice(model_config_bytes)?;
		let mut model = model_config.init(&device);
		load_safetensors(&mut model, weights_bytes)?;

		let mut tokenizer = Tokenizer::from_bytes(tokenizer_bytes)
			.map_err(|e| bevyhow!("tokenizer parse: {e}"))?;
		// align padding behavior with batch tokenisation
		use tokenizers::PaddingParams;
		use tokenizers::PaddingStrategy;
		if let Some(pp) = tokenizer.get_padding_mut() {
			pp.strategy = PaddingStrategy::BatchLongest;
		} else {
			tokenizer.with_padding(Some(PaddingParams {
				strategy: PaddingStrategy::BatchLongest,
				..Default::default()
			}));
		}

		Self {
			config,
			model,
			tokenizer,
			device,
		}
		.xok()
	}

	/// Compute sentence embeddings for `options`.
	///
	/// This is the heavy bit — for the all-MiniLM-L6-v2 model on CPU it
	/// is in the order of ~100ms per batch on desktop.
	pub fn get_embeddings(
		&mut self,
		options: impl IntoIterator<Item = impl Into<SmolStr>>,
	) -> Result<SentenceEmbeddings> {
		let options = options.into_iter().map(Into::into).collect::<Vec<_>>();
		let refs: Vec<&str> = options.iter().map(SmolStr::as_str).collect();
		let (input_ids, attention_mask) =
			tokenize_batch(&self.tokenizer, &refs, &self.device)?;
		let output =
			self.model.forward(input_ids, attention_mask.clone(), None);
		let pooled = mean_pool(output.hidden_states, attention_mask);
		let pooled = if self.config.normalize_embeddings {
			normalize_l2(pooled)
		} else {
			pooled
		};
		SentenceEmbeddings::new(options, pooled).xok()
	}

	/// Returns the entity from `options` whose [`Sentence`] is closest to
	/// `target`. Entities lacking a [`Sentence`] are skipped.
	pub fn closest_sentence_entity(
		&mut self,
		target: impl Into<SmolStr>,
		options: impl IntoIterator<Item = Entity>,
		sentences: &Query<&Sentence>,
	) -> Result<Entity> {
		let options = options
			.into_iter()
			.filter_map(|e| sentences.get(e).ok().map(|s| (e, s)))
			.collect::<Vec<_>>();

		self.closest_option_index(target, options.iter().map(|c| c.1.0.clone()))
			.map(|i| options[i].0)
	}

	/// Returns the index of the option whose sentence is closest to `target`.
	pub fn closest_option_index(
		&mut self,
		target: impl Into<SmolStr>,
		options: impl IntoIterator<Item = SmolStr>,
	) -> Result<usize> {
		let embeddings = self
			.get_embeddings(core::iter::once(target.into()).chain(options))?;
		let scores = embeddings.scores_from_first()?;
		scores
			.iter()
			.enumerate()
			.max_by(|a, b| {
				a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal)
			})
			.ok_or_else(|| bevyhow!("No scores returned"))
			.map(|(i, _)| i)
	}
}

/// Container for a batch of sentence embeddings plus the input strings.
pub struct SentenceEmbeddings {
	/// One entry per input sentence, in input order.
	pub sentences: Vec<SmolStr>,
	/// Pooled (and optionally normalised) embeddings, shape
	/// `[n_sentences, hidden]`.
	pub embeddings: Tensor<2>,
}

impl SentenceEmbeddings {
	pub(crate) fn new(sentences: Vec<SmolStr>, embeddings: Tensor<2>) -> Self {
		Self {
			sentences,
			embeddings,
		}
	}

	/// Cosine similarity of every sentence against the first sentence
	/// (the "target" in [`Bert::closest_option_index`]). Returns `n - 1`
	/// scores, sentence-1 vs all others.
	pub fn scores_from_first(&self) -> Result<Vec<f32>> {
		let [n, _hidden] = self.embeddings.dims();
		if n < 2 {
			bevybail!("scores_from_first requires at least 2 sentences");
		}
		let target = self.embeddings.clone().narrow(0, 0, 1);
		let others = self.embeddings.clone().narrow(0, 1, n - 1);
		// rows are L2-normalised, so cosine sim is just the dot product
		let scores = (others * target).sum_dim(1).reshape([n - 1]);
		scores.into_data().try_into_vec::<f32>()?.xok()
	}

	/// Same as [`scores_from_first`](Self::scores_from_first) but returns
	/// `(sentence_index, score)` sorted by score descending.
	pub fn scores_sorted(
		&self,
		target_idx: usize,
	) -> Result<Vec<(usize, f32)>> {
		if target_idx != 0 {
			bevybail!(
				"scores_sorted currently only supports target_idx = 0 \
				(MiniLM helper)"
			);
		}
		let mut pairs: Vec<(usize, f32)> = self
			.scores_from_first()?
			.into_iter()
			.enumerate()
			// indices in `pairs` correspond to options[1..], so shift back
			.map(|(i, s)| (i + 1, s))
			.collect();
		pairs.sort_by(|a, b| {
			b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal)
		});
		Ok(pairs)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A store missing the model names the file and how to seed it.
	#[beet_core::test]
	async fn an_unseeded_store_says_how_to_seed() {
		Bert::load(&BlobStore::temp(), BertConfig::default())
			.await
			.err()
			.unwrap()
			.to_string()
			.xpect_contains("no `config.json`")
			.xpect_contains("Bert::seed");
	}

	/// End-to-end sentence-similarity check: seeds a store with the
	/// all-MiniLM-L6-v2 model, loads it back, runs the bert forward pass, and
	/// verifies cosine similarity ranks the obvious match first.
	///
	/// Network-bound (~90MB download) so `#[ignore]` keeps test runs fast. Run
	/// explicitly via:
	/// `cargo test -p beet_ml --features bevy_default works -- --ignored`.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test(timeout_ms = 600_000)]
	#[ignore = "downloads ~90MB of model weights; run with --ignored"]
	async fn works() {
		pretty_env_logger::try_init().ok();
		let store = BlobStore::temp();
		Bert::seed(&store, &BertSourceConfig::default())
			.await
			.unwrap();
		let mut bert = Bert::load(&store, BertConfig::default()).await.unwrap();
		let embeddings = bert
			.get_embeddings([
				"The cat sits outside",
				"A man is playing guitar",
				"I love pasta",
				"The new movie is awesome",
				"The cat plays in the garden",
				"A woman watches TV",
				"The new movie is so great",
				"Do you like pizza?",
			])
			.unwrap();
		let results = embeddings.scores_sorted(0).unwrap();
		embeddings.sentences[results[0].0]
			.as_str()
			.xpect_eq("The cat plays in the garden");
	}
}

/// Loads HuggingFace bert safetensors into a fresh [`BertModel`].
///
/// The HuggingFace key naming differs from burn's `TransformerEncoder`;
/// the remap below mirrors the one in `minilm-burn::loader`.
fn load_safetensors(model: &mut BertModel, bytes: Vec<u8>) -> Result<()> {
	use burn_store::KeyRemapper;

	let key_mappings: Vec<(&str, &str)> = vec![
		// strip the `bert.` prefix
		("^bert\\.(.+)", "$1"),
		// `encoder.layer.N` → `encoder.layers.N`
		("encoder\\.layer\\.([0-9]+)", "encoder.layers.$1"),
		// attention
		("attention\\.self\\.query", "mha.query"),
		("attention\\.self\\.key", "mha.key"),
		("attention\\.self\\.value", "mha.value"),
		("attention\\.output\\.dense", "mha.output"),
		("attention\\.output\\.LayerNorm", "norm_1"),
		// feed-forward
		("intermediate\\.dense", "pwff.linear_inner"),
		("(layers\\.[0-9]+)\\.output\\.dense", "$1.pwff.linear_outer"),
		("(layers\\.[0-9]+)\\.output\\.LayerNorm", "$1.norm_2"),
		// embeddings
		("embeddings\\.LayerNorm", "embeddings.layer_norm"),
	];

	let remapper = KeyRemapper::from_patterns(key_mappings)?;
	let mut store = SafetensorsStore::from_bytes(Some(bytes))
		.with_from_adapter(PyTorchToBurnAdapter)
		.remap(remapper);
	model.load_from(&mut store)?;
	Ok(())
}
