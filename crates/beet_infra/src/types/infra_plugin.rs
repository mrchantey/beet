use beet_core::prelude::*;
#[cfg(all(feature = "deploy", not(target_arch = "wasm32")))]
use beet_net::prelude::*;

/// The infra runtime + the deploy block/action type registrations, so adding
/// `InfraPlugin` makes every compiled deploy type spawnable by tag (eg
/// `<CloudflareWorkerBlock/>`, `<TofuApply/>`) independent of the example
/// wiring. Each `register_type` is gated by the same feature as the type's
/// definition, so only the types actually compiled register.
///
/// The plugin itself is target-agnostic: the *definitions* (blocks, variables)
/// register everywhere, so a wasm consumer can author and serialize a stack, and
/// only the deploy actions — which shell out — are native-only.
#[derive(Default)]
pub struct InfraPlugin;

impl Plugin for InfraPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<AsyncPlugin>();
		#[cfg(feature = "deploy")]
		app.install_types::<beet_router::prelude::RouterPlugin>();

		// the identity every declaration composes its name from, registered in
		// every native build so `<Stack stage="shared"/>` authors anywhere, and
		// this launch's deploy mechanics beside it. `Deployment` is a resource
		// rather than derived per read, so one launch publishes every artifact
		// under one id.
		app.register_type::<crate::prelude::Stack>()
			.init_resource::<crate::prelude::Deployment>();
		// ..and where its resources land at each provider, spreads on the
		// stack or an ancestor resolved by ancestry (never the environment).
		app.register_type::<crate::prelude::AwsRegion>()
			.register_type::<crate::prelude::IdentityCenter>()
			.register_type::<crate::prelude::CloudflareAccount>()
			.register_type::<crate::prelude::CloudflareZone>()
			.register_type::<crate::prelude::WranglerDev>();

		// the deploy render schedule: every declaration lands before any render
		// reads the grant pool. Target-agnostic like the definitions, so a wasm
		// consumer renders the stack it cannot apply.
		use crate::prelude::DeployRender;
		use crate::prelude::DeployRenderSet;
		app.init_schedule(DeployRender);
		app.configure_sets(
			DeployRender,
			(DeployRenderSet::Declare, DeployRenderSet::Render).chain(),
		);

		// the store declarations' shared vocabulary, feature-free so a lean
		// binary reads the same declaration a deploy does: the marker
		// naming which store block is the package store (one per world by its own
		// insert hook, storeless markers checked at render) and the block
		// naming a store this deploy does not create.
		app.register_type::<crate::prelude::PackageStoreBlock>()
			.register_type::<crate::prelude::StoreUriBlock>()
			.register_type::<crate::prelude::PrefixExpiry>()
			.register_type::<crate::prelude::S3StorageClass>()
			.add_systems(
				DeployRender,
				crate::blocks::assert_package_store_blocks
					.in_set(DeployRenderSet::Render),
			);
		// ..and the runtime half of every store declaration: one observer on
		// the erased half attaching the live store, so the deploy meaning (the
		// render systems) and the runtime meaning hang off the one entity the
		// markup declared, whatever kind of store it is (a bucket, a table, a
		// bare uri). On every target: a kind this build has no backend for
		// errors at attach, with guidance.
		app.add_observer(crate::blocks::attach_store);

		// the deploy `Variable` + its value resolution, a field of the blocks'
		// `env_vars` (always compiled, in `types/`).
		app.register_type::<crate::types::Variable>()
			.register_type::<crate::types::VariableSource>();

		// where a runner's process runs: an environment, its fragments, its
		// engine and the two routes over it, spawnable by tag
		#[cfg(all(feature = "environments", not(target_arch = "wasm32")))]
		app.register_type::<crate::prelude::Environment>()
			.register_type::<crate::prelude::Fragment>()
			.register_type::<crate::prelude::ImageBuildDir>()
			.register_type::<crate::prelude::DirectEngine>()
			.register_type::<crate::prelude::ResolvedEnvironment>()
			.register_type::<crate::prelude::PodmanEngine>()
			.register_type::<crate::prelude::ProvisionEnvironment>()
			.register_type::<crate::prelude::RunInEnvironment>()
			.install_types::<(
				crate::prelude::RustFragment,
				crate::prelude::InfraFragment,
				crate::prelude::GatewayFragment,
			)>();
		#[cfg(all(feature = "env_sandbox", target_os = "linux"))]
		app.register_type::<crate::prelude::HakoniwaEngine>();

		// the blocks a beet *package* declares (the bucket it is served from,
		// the stores it records to), so `<S3BucketBlock label="package"/>` and
		// `<DynamoTableBlock label="events"/>` spawn by tag in any build
		// carrying their default-on binding features: a bucket for bytes, a
		// table for rows.
		#[cfg(feature = "bindings_aws_common")]
		app.register_type::<crate::prelude::S3BucketBlock>()
			.add_systems(
				DeployRender,
				(
					crate::types::declare::<crate::prelude::S3BucketBlock>
						.in_set(DeployRenderSet::Declare),
					crate::types::render::<crate::prelude::S3BucketBlock>
						.in_set(DeployRenderSet::Render),
				),
			);
		#[cfg(feature = "bindings_aws_dynamo")]
		app.register_type::<crate::prelude::DynamoTableBlock>()
			.add_systems(
				DeployRender,
				(
					crate::types::declare::<crate::prelude::DynamoTableBlock>
						.in_set(DeployRenderSet::Declare),
					crate::types::render::<crate::prelude::DynamoTableBlock>
						.in_set(DeployRenderSet::Render),
				),
			);

		// the serverless function, so a stack authors `<LambdaBlock
		// label="rollup"/>` from markup rather than only from Rust.
		#[cfg(feature = "lambda_block")]
		app.register_type::<crate::prelude::LambdaBlock>()
			.add_systems(
				DeployRender,
				(
					crate::types::declare::<crate::prelude::LambdaBlock>
						.in_set(DeployRenderSet::Declare),
					crate::prelude::LambdaBlock::render
						.in_set(DeployRenderSet::Render),
				),
			);

		// the container service and the box, authored by tag like the
		// function, ie `<LightsailBlock allow_ssh=true>`
		#[cfg(feature = "fargate_block")]
		app.register_type::<crate::prelude::FargateBlock>()
			.register_type::<crate::prelude::ContainerImage>()
			.add_systems(
				DeployRender,
				(
					crate::types::declare::<crate::prelude::FargateBlock>
						.in_set(DeployRenderSet::Declare),
					crate::prelude::FargateBlock::render
						.in_set(DeployRenderSet::Render),
				),
			);
		#[cfg(feature = "lightsail_block")]
		app.register_type::<crate::prelude::LightsailBlock>()
			.register_type::<crate::prelude::CaddyHost>()
			.register_type::<crate::prelude::LightsailNetworking>()
			.add_systems(
				DeployRender,
				(
					crate::types::declare::<crate::prelude::LightsailBlock>
						.in_set(DeployRenderSet::Declare),
					crate::prelude::LightsailBlock::render
						.in_set(DeployRenderSet::Render),
				),
			);
		// a hostname a compute publishes, declared as the block's child
		#[cfg(any(
			feature = "lambda_block",
			feature = "fargate_block",
			feature = "lightsail_block",
			feature = "cloudflare_dns"
		))]
		app.register_type::<crate::prelude::DnsRecord>()
			.add_systems(
				DeployRender,
				crate::prelude::DnsRecords::assert_one_owner
					.in_set(DeployRenderSet::Render),
			);
		#[cfg(feature = "cloudflare_dns")]
		app.add_systems(
			DeployRender,
			crate::types::render::<crate::prelude::CloudflareFailoverBlock>
				.in_set(DeployRenderSet::Render),
		);
		// the off-account cold store, spawned by tag (`<R2BucketBlock
		// label="cold-backups" location="weur"/>`); its grants name the parked
		// credential an AWS compute lowers to a parameter read.
		#[cfg(feature = "cloudflare_dns")]
		app.register_type::<crate::prelude::R2BucketBlock>()
			.add_systems(
				DeployRender,
				(
					crate::types::declare::<crate::prelude::R2BucketBlock>
						.in_set(DeployRenderSet::Declare),
					crate::types::render::<crate::prelude::R2BucketBlock>
						.in_set(DeployRenderSet::Render),
				),
			);

		// the recurring timer and the relation naming the runtime it invokes, ie
		// `<ScheduledJobBlock {ComputeRef($entity:rollup)}
		// schedule="0 3 * * *" path="analytics/rollup"/>`.
		app.register_type::<crate::prelude::ScheduledJobBlock>()
			.register_type::<crate::prelude::ComputeRef>()
			.register_type::<crate::prelude::ComputeRefs>()
			.add_systems(
				DeployRender,
				crate::prelude::ScheduledJobBlock::render
					.in_set(DeployRenderSet::Render),
			);

		// the atproto handles a domain publishes, read off the accounts it
		// names (`<AtprotoHandleBlock domain="beet.org" accounts=[$entity:beet_org,
		// $entity:pete]/>`), the accounts themselves, and the post-apply probe asking
		// the network whether each resolves. Definitions, so every target: a
		// wasm consumer authors the stack it cannot apply.
		// The lexicons a domain names the publisher of, likewise
		// (`<AtprotoLexiconBlock domain="beet.org" account=$entity:beet_org/>`),
		// with the step publishing them and the probe resolving each.
		#[cfg(feature = "atproto")]
		app.install_types::<beet_net::prelude::AtprotoPlugin>()
			.register_type::<crate::prelude::AtprotoHandleBlock>()
			.register_type::<crate::prelude::AtprotoHandleProbe>()
			.register_type::<crate::prelude::AtprotoLexiconBlock>()
			.register_type::<crate::prelude::AtprotoLexiconPublish>()
			.register_type::<crate::prelude::AtprotoLexiconProbe>()
			.add_systems(
				DeployRender,
				(
					crate::types::declare::<crate::prelude::AtprotoHandleBlock>
						.in_set(DeployRenderSet::Declare),
					crate::types::declare::<crate::prelude::AtprotoLexiconBlock>
						.in_set(DeployRenderSet::Declare),
					crate::prelude::AtprotoHandleBlock::render
						.in_set(DeployRenderSet::Render),
					crate::prelude::AtprotoLexiconBlock::render
						.in_set(DeployRenderSet::Render),
				),
			);

		// the network and the database, spawned by tag (`<VpcBlock bx:ref="net"
		// label="net"/>`, `<RdsPostgresBlock label="db" {VpcRef($entity:net)}/>`) in
		// any build carrying them, and the relations their consumers name them
		// through.
		#[cfg(feature = "vpc_block")]
		app.register_type::<crate::prelude::VpcBlock>()
			.register_type::<crate::prelude::VpcRef>()
			.register_type::<crate::prelude::VpcRefs>()
			.register_type::<crate::prelude::SubnetTier>()
			.add_systems(
				DeployRender,
				crate::types::render::<crate::prelude::VpcBlock>
					.in_set(DeployRenderSet::Render),
			);
		// the account-wide topic, spawned by tag (`<SnsTopicBlock
		// label="ses-events" name="beetmash-ses-events"/>`).
		#[cfg(feature = "sns_topic_block")]
		app.register_type::<crate::prelude::SnsTopicBlock>()
			.add_systems(
				DeployRender,
				crate::types::render::<crate::prelude::SnsTopicBlock>
					.in_set(DeployRenderSet::Render),
			);
		#[cfg(feature = "rds_postgres_block")]
		app.register_type::<crate::prelude::RdsPostgresBlock>()
			.register_type::<crate::prelude::DatabaseRef>()
			.register_type::<crate::prelude::DatabaseRefs>()
			.add_systems(
				DeployRender,
				(
					crate::types::declare::<crate::prelude::RdsPostgresBlock>
						.in_set(DeployRenderSet::Declare),
					crate::prelude::RdsPostgresBlock::render
						.in_set(DeployRenderSet::Render),
				),
			);

		// the secret label every generated credential is named by, ie the
		// `<EnsureSecret secret="db-password"/>` attribute.
		app.register_type::<SecretRef>();

		// the stack's secret store and the secrets a runtime reads from it, in
		// every build since a deployed box reads its own: parameter store
		// (`<SsmSecrets/>`, the implicit declaration), a `<SecretBlock/>` and
		// the compute relation granting read on it.
		app.register_type::<crate::prelude::SsmSecrets>()
			.add_observer(crate::types::attach_ssm_secrets)
			.register_type::<crate::prelude::SecretBlock>()
			.register_type::<crate::prelude::ReadsSecrets>()
			.register_type::<crate::prelude::Reaches>()
			.add_observer(crate::blocks::attach_secret_block);
		// the package's runtime key a deployed box reads from the same store
		#[cfg(not(target_arch = "wasm32"))]
		app.add_observer(crate::types::attach_runtime_key);
		// ..and its deploy meaning, the write-only parameter, versioned by its
		// record in the secrets document the vault layer loads
		#[cfg(all(feature = "bindings_aws_ssm", feature = "vault"))]
		app.add_systems(
			DeployRender,
			(
				crate::types::declare::<crate::prelude::SecretBlock>
					.in_set(DeployRenderSet::Declare),
				crate::prelude::SecretBlock::render
					.in_set(DeployRenderSet::Render),
			),
		);
		// ..and the secrets document surface (`<Secrets/>`, the verbs) with
		// the document store declaration (`<DocumentSecrets path=".."/>`), on
		// every target the vault layer compiles.
		#[cfg(feature = "vault")]
		app.install_types::<beet_net::prelude::SecretsPlugin>()
			.register_type::<crate::prelude::DocumentSecrets>()
			.add_observer(crate::types::attach_document_secrets);

		// the zone a block publishes into, a field of every block that names a
		// hostname. Registered wherever the module compiles, since a block
		// authored by tag can only carry one if the type it holds resolves.
		#[cfg(any(
			feature = "lambda_block",
			feature = "fargate_block",
			feature = "lightsail_block",
			feature = "cloudflare_dns"
		))]
		app.register_type::<crate::prelude::DnsProvider>();

		// the mail stack, spawned by tag: the domain declaration
		// (`<MailDomainBlock domain="stalwart.beetmash.com"/>`), the box that
		// serves it, and the identity inputs both are authored from. Definitions,
		// so every target: a wasm consumer can author the stack it cannot deploy.
		//
		// Both mail blocks render bespoke, because both read the relay composed
		// beside the domains: the domain emits against it, and the box emits its
		// SES sending identity only if some domain resolves SES.
		#[cfg(feature = "mail")]
		app.add_systems(
			DeployRender,
			(
				(
					crate::prelude::MailDomainBlock::declare,
					// the box declares one variable of its own, the DANE pin
					crate::types::declare::<crate::prelude::StalwartBlock>,
				)
					.in_set(DeployRenderSet::Declare),
				(
					crate::prelude::MailDomainBlock::render,
					crate::prelude::StalwartBlock::render,
				)
					.in_set(DeployRenderSet::Render),
			),
		);
		// the relays a domain composes to say where its outbound mail leaves
		// through, ie `<MailDomainBlock domain=".." {SesRelay}/>`; absent both,
		// the box delivers directly.
		#[cfg(feature = "mail")]
		app.register_type::<crate::prelude::MailDomainBlock>()
			.register_type::<crate::prelude::MailRecords>()
			.register_type::<crate::prelude::SesRelay>()
			.register_type::<crate::prelude::ComailRelay>()
			.register_type::<crate::prelude::StalwartBlock>()
			.register_type::<crate::prelude::Member>()
			.register_type::<crate::prelude::Mailbox>()
			.register_type::<crate::prelude::Alias>()
			.register_type::<crate::prelude::MtaStsPolicy>()
			.register_type::<crate::prelude::MtaStsMode>();

		// the cloudflare deploy blocks, spawned by tag. Definitions, so every target.
		#[cfg(feature = "cloudflare_block")]
		app.register_type::<crate::prelude::CloudflareWorkerBlock>()
			.register_type::<crate::prelude::R2BucketRef>()
			.register_type::<crate::prelude::R2BucketRefs>()
			.register_type::<crate::prelude::CloudflareContainerBlock>();

		// the cloudflare config components + the directly-spawnable cloudflare
		// deploy actions (`#[action]` + `#[reflect(Component,
		// Default)]`), all of which drive `wrangler` as a child process.
		#[cfg(all(feature = "cloudflare_block", not(target_arch = "wasm32")))]
		app.register_type::<crate::prelude::CloudflareBucketEnsure>()
			.register_type::<crate::prelude::CloudflareWatch>()
			.register_type::<crate::prelude::CloudflareDestroy>()
			.register_type::<crate::prelude::CloudflareWorkerBuildAction>()
			.register_type::<crate::prelude::CloudflareWorkerDeployAction>()
			.register_type::<crate::prelude::CloudflareContainerDeployAction>()
			.register_type::<crate::prelude::WranglerDevServe>()
			.add_systems(
				DeployRender,
				crate::actions::assert_apply_before_worker
					.in_set(DeployRenderSet::Render),
			);

		// the tofu apply action + its layer settings (`<TofuApply layer="storage"/>`),
		// and the zone edge setup/purge (the whole `actions` module is gated on
		// `deploy`, and is native-only).
		#[cfg(all(feature = "deploy", not(target_arch = "wasm32")))]
		app
			// the IaC verb routes a `<Stack>` hosts, registered beside the verbs
			// themselves rather than by whichever crate happens to author markup.
			.install_types::<(
				crate::prelude::DeployRoutes,
				// the one thing about this launch's deploy mechanics an entry
				// authors: where its state lives, a property of the operator rather
				// than of any stack.
				crate::prelude::S3StateBackend,
			)>()
			.register_type::<crate::prelude::TofuApply>()
			// the two teardown steps: `tofu destroy`, and the state carriers it
			// leaves behind. They converge either side of the apply, so a destroy
			// group runs them in the opposite order to this list.
			.register_type::<crate::prelude::TofuDestroy>()
			.register_type::<crate::prelude::StackTeardown>()
			.register_type::<crate::prelude::CloudflareZoneSetup>()
			.register_type::<crate::prelude::CloudflareApexRedirect>()
			.register_type::<crate::prelude::CloudflarePurgeCache>();

		// the create-if-missing secret step, which every stack holding a
		// generated credential runs before its apply.
		#[cfg(all(feature = "deploy", not(target_arch = "wasm32")))]
		app.register_type::<crate::prelude::EnsureSecret>()
			// the stack's ssh certificate authority, minted before the apply
			// that boots a box trusting it, and the session a stack's
			// `<stack>/ssh` route opens on one of its boxes through it
			.register_type::<crate::prelude::EnsureSshAuthority>()
			.register_type::<crate::prelude::SshShell>()
			// the package's runtime key, minted and rolled by the deploy before
			// the apply booting a runtime reading it, and the plain verb
			// pushing a pending key; a stack declaring one without the step
			// refuses to render
			.register_type::<crate::prelude::EnsureRuntimeKey>()
			.register_type::<crate::prelude::RuntimeKeyRoll>()
			.add_systems(
				DeployRender,
				crate::types::refuse_unminted_runtime_keys
					.in_set(DeployRenderSet::Render),
			);
		// an entry's deploy credentials, declared at its root since its one
		// secrets document holds one per provider however many stacks it
		// deploys, each landing its handle for the deploy gate. The AWS one is
		// gated with the IAM lowering it renders (`AwsDeployPolicy`); the
		// Cloudflare one reads declared type names, so it needs no bindings.
		#[cfg(all(
			feature = "deploy",
			feature = "bindings_aws_common",
			not(target_arch = "wasm32")
		))]
		app.register_type::<crate::prelude::AwsDeployCredential>()
			.add_observer(
				crate::credentials::attach_deploy_credential::<
					crate::prelude::AwsDeployCredential,
				>,
			)
			// a person's Identity Center sign in, and the invite adding one
			.install_types::<crate::prelude::SsoRoutes>()
			.register_type::<crate::prelude::SsoLogin>()
			.register_type::<crate::prelude::SsoLogout>()
			.register_type::<crate::prelude::SsoStatus>()
			.register_type::<crate::prelude::SsoInvite>()
			// the account it deploys into, converged before it
			.register_type::<crate::prelude::AwsAccount>()
			.add_observer(
				crate::credentials::attach_deploy_account::<
					crate::prelude::AwsAccount,
				>,
			);
		#[cfg(all(feature = "deploy", not(target_arch = "wasm32")))]
		app.register_type::<crate::prelude::CloudflareDeployCredential>()
			.register_type::<crate::prelude::DeployGate>()
			.install(RouteParams::declare_on::<
				crate::prelude::DeployGate,
				crate::credentials::ElevationParams,
			>())
			.add_observer(
				crate::credentials::attach_deploy_credential::<
					crate::prelude::CloudflareDeployCredential,
				>,
			)
			// one gate in front of a package's verb across its gated stacks
			.add_observer(crate::credentials::gate_matrix)
			// the package verb closing its deploy accounts
			.register_type::<crate::prelude::CloseDeployAccounts>();
		// the store's export into a secrets document, the restore back out
		// of one, and a human's removal, in every deploy build
		#[cfg(all(feature = "deploy", not(target_arch = "wasm32")))]
		app.register_type::<crate::prelude::SecretsExport>()
			.register_type::<crate::prelude::SecretsRestore>()
			.register_type::<crate::prelude::SecretsRevoke>();

		// the mail stack's deploy verbs: the sovereign signing key minted
		// before the apply that publishes it, the comail enrolment check that
		// hands over the records a human enrolled and the scheduled poll that
		// gives its alarms something to read, the pre-apply data snapshot,
		// reverse record, declarative apply into the mail server's own data
		// store, mta-sts policy host, end-to-end probe, two liveness checks,
		// restore drill and zone audit.
		#[cfg(all(
			feature = "deploy",
			feature = "mail",
			not(target_arch = "wasm32")
		))]
		app.register_type::<crate::prelude::EnsureDkimKey>()
			.register_type::<crate::prelude::ComailEnroll>()
			.register_type::<crate::prelude::ComailDeliverability>()
			.register_type::<crate::prelude::EipReverseDns>()
			.register_type::<crate::prelude::EipReverseDnsReset>()
			.register_type::<crate::prelude::StalwartSnapshot>()
			// the opt-in teardown half of the snapshot, for a disposable stage
			.register_type::<crate::prelude::StalwartSnapshotPrune>()
			.register_type::<crate::prelude::StalwartProvision>()
			// the DANE pin, read after provision and published by the apply
			// that follows it
			.register_type::<crate::prelude::MailDane>()
			.register_type::<crate::prelude::MtaStsPublish>()
			.register_type::<crate::prelude::MtaStsUnpublish>()
			.register_type::<crate::prelude::MailProbe>()
			.register_type::<crate::prelude::MailCredentials>()
			.register_type::<crate::prelude::MailReports>()
			.register_type::<crate::prelude::MailHealth>()
			.register_type::<crate::prelude::MailRestoreDrill>()
			.register_type::<crate::prelude::MailRestore>()
			// the drill's copy selector, so `source_snapshot="Cold"` resolves
			// the variant rather than silently keeping the archive default.
			.register_type::<crate::prelude::SnapshotSource>()
			// the cold copy's two verbs: the push that runs the box's timer
			// now, and the probe that reads all three prefixes back (the
			// export into it is the generic `<SecretsExport/>`).
			.register_type::<crate::prelude::MailColdPush>()
			.register_type::<crate::prelude::MailColdProbe>()
			.register_type::<crate::prelude::ZoneAudit>()
			.register_type::<crate::prelude::AllowedRecord>()
			// the audit's scope selector, so `<ZoneAudit scope="Zone"/>`
			// resolves the variant rather than silently keeping the default.
			.register_type::<crate::prelude::ZoneAuditScope>()
			// the two paired declarations, each spawning its up-action and its
			// down-action from one tag at one file position, so the deploy and
			// teardown groups cannot drift apart.
			.install_types::<(
				crate::prelude::EipReverseRecord,
				crate::prelude::MtaStsPolicyHost,
			)>();

		// publishing a package: the runtimes a deploy builds into it before
		// releasing them (`<NativeRuntime/>`, `<WebRuntime/>`), its derived
		// files (`<Derive/>`), the push compiling, releasing and publishing it
		// into the package store (`<PackagePush/>`), and the one sync between
		// any two stores (`<StoreSync src=".." dest=$entity:bucket/>`). Plain fs
		// and `BlobStore` work, so none needs a cloud backend.
		#[cfg(all(feature = "deploy", not(target_arch = "wasm32")))]
		app.register_type::<crate::prelude::NativeRuntime>()
			.register_type::<crate::prelude::WebRuntime>()
			.register_type::<crate::prelude::Derive>()
			.register_type::<crate::prelude::PackagePush>()
			.register_type::<crate::prelude::StoreSync>();

		// the CloudWatch tail and the target it composes its log group from.
		#[cfg(all(feature = "deploy", not(target_arch = "wasm32")))]
		app.register_type::<crate::prelude::AwsWatch>()
			.register_type::<crate::prelude::WatchTarget>();
		// the watch of each compute's default label, ie `<LightsailWatch/>`
		#[cfg(all(
			feature = "deploy",
			feature = "lambda_block",
			not(target_arch = "wasm32")
		))]
		app.install_types::<crate::prelude::LambdaWatch>();
		#[cfg(all(
			feature = "deploy",
			feature = "lightsail_block",
			not(target_arch = "wasm32")
		))]
		app.install_types::<crate::prelude::LightsailWatch>();
		#[cfg(all(
			feature = "deploy",
			feature = "fargate_block",
			not(target_arch = "wasm32")
		))]
		app.install_types::<crate::prelude::FargateWatch>();

		// the full-lifecycle smoke-test action: reads a bucket's `BlobStore` (so
		// `aws`-gated like the store) and lives in the `actions` module (so
		// `deploy`-gated and native-only). Register it only when all three compile it.
		#[cfg(all(
			feature = "deploy",
			feature = "aws",
			not(target_arch = "wasm32")
		))]
		app.register_type::<crate::prelude::LifecycleProbe>();

		// the step that makes a running Lightsail box run the release its
		// stage serves, the counterpart to its machine-config-only user data
		#[cfg(all(
			feature = "deploy",
			feature = "lightsail_block",
			not(target_arch = "wasm32")
		))]
		app.register_type::<crate::prelude::LightsailRelease>();

		// the docker/podman image build action + its engine selector. It lives in
		// the `actions` module, so it is `deploy`-gated and native-only like the
		// rest of them, on top of the `fargate_block` its own module is cut by.
		#[cfg(all(
			feature = "deploy",
			feature = "fargate_block",
			not(target_arch = "wasm32")
		))]
		app.register_type::<crate::prelude::BuildDockerImage>()
			.register_type::<crate::prelude::ContainerEngine>();
	}
}

// native-only, matching the deploy/mail verbs the plugin registers: those types
// do not exist in a wasm build, so their tag tests cannot either.
#[cfg(all(
	test,
	feature = "mail",
	feature = "deploy",
	not(target_arch = "wasm32")
))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	#[cfg(feature = "scheduled_job_block")]
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	/// The world an entry's markup builds into: the plugin under test plus the
	/// document machinery a `.bsx` load runs through.
	fn spawn(markup: &str) -> World {
		let mut world =
			(AsyncPlugin, ScenePlugin, RecordPlugin, InfraPlugin).into_world();
		BsxParser::spawn(&mut world, markup).unwrap();
		world.flush();
		world
	}

	/// The mail stack authors from markup, which is the whole reason its types
	/// reflect: an entry declares the domain and the box as tags, and the
	/// cross-block references are `bx:ref` relations resolving to the
	/// declaration entities (forwards or backwards, the resolver handles both).
	///
	/// REGRESSION: `MailDomainBlock` and `StalwartBlock` were not registered
	/// (they hold a `DnsProvider`, which was not `Reflect`), so both tags
	/// resolved to nothing and an entry declaring them built an empty stack
	/// that deployed successfully.
	#[beet_core::test]
	fn the_mail_blocks_spawn_by_tag() {
		let mut world = spawn(
			r#"<Entity>
				<MailDomainBlock
					domain="news.beetmash.com"
					mail_host="mail.beetmash.com"
					report_domain="stalwart.beetmash.com"
					catch_all="publications"
					mailboxes=[{localpart:"publications"}]
					aliases=[{localpart:"blog", target:"publications"}]
					mta_sts={mode:Enforce}/>
				<StalwartBlock label="mail" hostname="mail.beetmash.com"
					blob_bucket="mail-blobs"
					{VpcRef($entity:net)}/>
				<VpcBlock bx:ref="net" label="net"/>
			</Entity>"#,
		);
		let domain = world.query::<&MailDomainBlock>().single(&world).unwrap();
		domain.domain().as_str().xpect_eq("news.beetmash.com");
		domain
			.report_domain()
			.as_str()
			.xpect_eq("stalwart.beetmash.com");
		domain.mailboxes().len().xpect_eq(1);
		domain.aliases()[0]
			.target()
			.as_str()
			.xpect_eq("publications");
		domain.mta_sts().mode().xpect_eq(MtaStsMode::Enforce);
		domain.validate().unwrap();

		let (mail_box, vpc_ref) = world
			.query::<(&StalwartBlock, &VpcRef)>()
			.single(&world)
			.unwrap();
		mail_box.validate().unwrap();
		// each relation resolves to the entity carrying the declared block
		world
			.entity(vpc_ref.0)
			.get::<VpcBlock>()
			.unwrap()
			.label()
			.as_str()
			.xpect_eq("net");
	}

	/// A mailbox's filters author inline in its `mailboxes` value, nested
	/// lists and all, and come out validated.
	#[beet_core::test]
	fn filters_deserialize_from_bsx() {
		let mut world = spawn(
			r#"<MailDomainBlock
				domain="beetmash.com"
				mail_host="mail.beetmash.com"
				mailboxes=[{localpart:"info", filters:[
					{folder:"Reports/Robots", read:true, from:["noreply@example.com", "@alerts.example.com"]},
					{folder:"Digests", subject:["Daily digest"]},
				]}]/>"#,
		);
		let domain = world.query::<&MailDomainBlock>().single(&world).unwrap();
		let filters = domain.mailboxes()[0].filters();
		filters.len().xpect_eq(2);
		filters[0].folder().as_str().xpect_eq("Reports/Robots");
		filters[0].read().xpect_true();
		filters[0].from().len().xpect_eq(2);
		filters[1].read().xpect_false();
		filters[1].subject()[0].as_str().xpect_eq("Daily digest");
		domain.validate().unwrap();
	}

	/// The relay is composed BESIDE the domain rather than named as a field, so
	/// it authors as a spread and resolves by ancestry: a stack-level one covers
	/// every domain under it, a domain's own overrides it, and neither is the
	/// default.
	///
	/// A relay component the binary did not register would resolve to nothing,
	/// and a stack whose author wrote `{SesRelay}` would deploy delivering
	/// directly: green, and quietly a different mail system.
	#[beet_core::test]
	fn the_relays_spawn_as_spreads_and_resolve_by_ancestry() {
		let mut world = spawn(
			r#"<Entity {SesRelay{events_topic:"acme-ses-events"}}>
				<MailDomainBlock domain="stalwart.example.com" mail_host="mail.example.com"/>
				<MailDomainBlock domain="news.example.com" mail_host="mail.example.com"
					{ComailRelay}/>
			</Entity>"#,
		);
		let mut domains = world
			.query::<(Entity, &MailDomainBlock)>()
			.iter(&world)
			.map(|(entity, block)| (entity, block.domain().clone()))
			.collect::<Vec<_>>();
		domains.sort_by_key(|(_, domain)| domain.clone());
		let resolved = world.with_state::<RelayQuery, _>(|relays| {
			domains
				.iter()
				.map(|(entity, domain)| {
					relays.resolve(*entity, domain).unwrap()
				})
				.collect::<Vec<_>>()
		});
		// the ancestor's, inherited by the domain that declares none
		resolved[1].xpect_eq(RelayMode::Ses(
			SesRelay::default().with_events_topic("acme-ses-events"),
		));
		// ..and the domain's own, which wins over it
		resolved[0].xpect_eq(RelayMode::Comail(ComailRelay::default()));
	}

	/// A field DERIVED from another at construction cannot survive being
	/// reflect-patched over the type's default, since the default derived from
	/// the empty value. Both of these read back as the declaration means them.
	///
	/// REGRESSION: `report_domain` was copied from `domain` in the constructor,
	/// so a markup-declared domain addressed its DMARC reports to `dmarc@` with
	/// no domain at all.
	#[beet_core::test]
	fn derived_fields_survive_a_markup_declaration() {
		let mut world = spawn(
			r#"<MailDomainBlock domain="stalwart.beetmash.com" mail_host="mail.beetmash.com"/>"#,
		);
		world
			.query::<&MailDomainBlock>()
			.single(&world)
			.unwrap()
			.dmarc_value()
			.xpect_contains("rua=mailto:dmarc@stalwart.beetmash.com");
	}

	/// REGRESSION: the database's master-password variable was stored as a
	/// field composed from the label, so a markup-declared database asked the
	/// apply for `var._password` while `EnsureSecret` supplied `db_password`.
	#[cfg(feature = "rds_postgres_block")]
	#[beet_core::test]
	fn a_markup_declared_database_derives_its_password_variable() {
		let mut world =
			spawn(r#"<RdsPostgresBlock label="db" database="mail"/>"#);
		world
			.query::<&RdsPostgresBlock>()
			.single(&world)
			.unwrap()
			.password()
			.key()
			.as_str()
			.xpect_eq("db_password");
	}

	/// The recurring timer and the lambda it drives author as tags, with the
	/// cross-block reference an `ComputeRef` relation resolving to the
	/// lambda's declaration entity (a `bx:ref` may point forwards, the
	/// resolver handles it).
	///
	/// A block whose type does not register resolves to nothing at all, so an
	/// entry declaring a schedule would build a stack with no timer in it and
	/// deploy successfully. `LambdaBlock` was Rust-only until the schedule
	/// needed something to point at.
	#[cfg(feature = "scheduled_job_block")]
	#[beet_core::test]
	fn the_schedule_and_its_lambda_spawn_by_tag() {
		let mut world = spawn(
			r#"<Entity>
				<ScheduledJobBlock label="rollup-daily" {ComputeRef($entity:rollup)}
					schedule="0 3 * * *" path="analytics/rollup"/>
				<LambdaBlock bx:ref="rollup" label="rollup"/>
			</Entity>"#,
		);
		world
			.query::<&LambdaBlock>()
			.single(&world)
			.unwrap()
			.label()
			.as_str()
			.xpect_eq("rollup");
		let (schedule, target) = world
			.query::<(&ScheduledJobBlock, &ComputeRef)>()
			.single(&world)
			.unwrap();
		schedule.path().as_str().xpect_eq("analytics/rollup");
		// the defaults a declaration does not name still hold
		schedule.method().xpect_eq(HttpMethod::Post);
		schedule.timezone().as_str().xpect_eq("UTC");
		schedule.eventbridge_expression().unwrap();
		// the relation resolves forwards to the entity carrying the lambda
		world
			.entity(target.0)
			.get::<LambdaBlock>()
			.unwrap()
			.label()
			.as_str()
			.xpect_eq("rollup");
	}

	/// The audit's scope is authored as its variant name, so an entry-level
	/// audit that means the whole zone says so rather than inheriting the
	/// stack-scoped default. A misspelling errors at build (the reflect scalar
	/// path rejects a string naming no unit variant), which is what keeps this
	/// from silently reading as a working declaration.
	#[beet_core::test]
	fn the_audit_scope_authors_by_variant_name() {
		let mut world = spawn(r#"<ZoneAudit scope="Zone"/>"#);
		world
			.query::<&ZoneAudit>()
			.single(&world)
			.unwrap()
			.scope
			.xpect_eq(ZoneAuditScope::Zone);
	}

	/// A sync authors each end as a uri or as a reference to a declaration, and
	/// both are required, so a half-written tag errors at call rather than
	/// syncing the cwd onto itself; a `~` end is the home directory at parse.
	#[beet_core::test]
	fn the_store_sync_spawns_by_tag() {
		let mut world = spawn(
			r#"<Entity>
				<FsStore bx:ref="store" path="store"/>
				<StoreSync src="fs:~/.claude/projects" dest=$entity:store delete=true filter={exclude:["*/blobs/*"]}/>
			</Entity>"#,
		);
		let store = world.query_filtered_once::<Entity, With<FsStore>>()[0];
		let sync = world.query::<&StoreSync>().single(&world).unwrap();
		let home = env_ext::var("HOME").unwrap();
		sync.src.clone().xpect_eq(Some(StoreEnd::Uri(
			StoreUri::parse(&format!("fs:{home}/.claude/projects")).unwrap(),
		)));
		sync.dest.clone().xpect_eq(Some(StoreEnd::Store(store)));
		sync.delete.xpect_true();
		sync.filter
			.clone()
			.xpect_eq(GlobFilter::default().with_exclude("*/blobs/*"));
		sync.anonymous.xpect_false();
		sync.follow_symlinks.xpect_false();
	}

	/// The cold copy authors as one bucket tag beside the box that names it,
	/// and its verbs as tags naming what they carry: the drill's copy
	/// selector by variant (a misspelling errors at build rather than
	/// restoring the archive it was told not to), the export's target and
	/// series flag, and the probe's window as a duration string.
	#[beet_core::test]
	fn the_cold_copy_spawns_by_tag() {
		let mut world = spawn(
			r#"<Entity {CloudflareAccount("acct123")}>
				<R2BucketBlock label="cold-backups" location="weur"
					expire_prefixes=[{prefix:"sqlite/", expire_days:180}]/>
				<StalwartBlock label="mail" hostname="mail.beetmash.com"
					blob_bucket="mail-blobs" backup_bucket="mail-backups"
					cold_bucket="cold-backups"/>
				<MailRestoreDrill source_domain="beetmash.com" mailbox="probe"
					source_snapshot="Cold"/>
				<Secrets bx:ref="cold_export" label="mail-cold" path="secrets/export.toml"/>
				<SecretsExport document=$entity:cold_export dated=true/>
				<MailColdProbe max_age="12h"/>
			</Entity>"#,
		);
		let cold = world
			.query::<&R2BucketBlock>()
			.single(&world)
			.unwrap()
			.clone();
		cold.location().as_str().xpect_eq("weur");
		cold.expire_prefixes()[0].expire_days().xpect_eq(180);
		let mail_box = world.query::<&StalwartBlock>().single(&world).unwrap();
		mail_box.cold_bucket().as_str().xpect_eq("cold-backups");
		mail_box
			.cold_store([&cold].into_iter())
			.unwrap()
			.xpect_some();
		world
			.query::<&MailRestoreDrill>()
			.single(&world)
			.unwrap()
			.source_snapshot
			.xpect_eq(SnapshotSource::Cold);
		let export = world.query::<&SecretsExport>().single(&world).unwrap();
		export.dated.xpect_true();
		export.group.as_str().xpect_eq("default");
		// the target resolves to the declaration entity
		let declared = world.entity(export.document).get::<Secrets>().unwrap();
		declared.label.as_str().xpect_eq("mail-cold");
		declared.path.as_str().xpect_eq("secrets/export.toml");
		world
			.query::<&MailColdProbe>()
			.single(&world)
			.unwrap()
			.max_age
			.xpect_eq(Duration::from_secs(12 * 3600));
	}

	/// The post-apply verbs author as tags too, each naming what it works on
	/// rather than restating a composed name.
	///
	/// REGRESSION: `MailReports` was not registered, so a stack mounting
	/// `<MailReports/>` loaded the route with nothing on it.
	#[beet_core::test]
	fn the_mail_verbs_spawn_by_tag() {
		let mut world = spawn(
			r#"<Entity>
				<EnsureSecret secret="db-password" variable="db_password"/>
				<EnsureSshAuthority/>
				<SshShell/>
				<MailCredentials/>
				<MailReports/>
				<MailProbe mailbox="probe" sender_domain="news.beetmash.com"/>
				<ZoneAudit allowed=[{name:"beetmash.com", record_type:"MX", reason:"fastmail"}]/>
			</Entity>"#,
		);
		let secret = world.query::<&EnsureSecret>().single(&world).unwrap();
		secret.secret.label().as_str().xpect_eq("db-password");
		secret.variable.as_deref().unwrap().xpect_eq("db_password");
		world
			.query::<&EnsureSshAuthority>()
			.single(&world)
			.xpect_ok();
		// a verb, so it answers a request where a route mounts it
		world
			.query_filtered::<(), (
				With<SshShell>,
				With<beet_action::prelude::Action<Request, Response>>,
			)>()
			.single(&world)
			.xpect_ok();
		// ..and these two steps of a route's sequence, passing or answering
		type Step = beet_action::prelude::Action<
			Request,
			beet_action::prelude::Outcome<Request, Response>,
		>;
		world
			.query_filtered::<(), (With<MailCredentials>, With<Step>)>()
			.single(&world)
			.xpect_ok();
		world
			.query_filtered::<(), (With<MailReports>, With<Step>)>()
			.single(&world)
			.xpect_ok();
		world
			.query::<&MailProbe>()
			.single(&world)
			.unwrap()
			.sender_domain
			.as_str()
			.xpect_eq("news.beetmash.com");
		world.query::<&ZoneAudit>().single(&world).unwrap().allowed[0]
			.reason()
			.as_str()
			.xpect_eq("fastmail");
	}

	/// Where this launch keeps its tofu state is a property of the operator, so
	/// the tag lands on the process `Deployment` rather than on a stack. Both
	/// halves are optional, and declaring neither is the normal case: an
	/// account's own bucket, wherever it already is, found rather than named.
	#[beet_core::test]
	fn the_state_bucket_declaration_reaches_the_launch() {
		let halves = |markup: &str| {
			let world = spawn(markup);
			let StackBackend::S3(s3) =
				world.resource::<Deployment>().backend().clone()
			else {
				unreachable!("the default backend is s3 in an aws build")
			};
			(s3.bucket().clone(), s3.region().clone())
		};
		halves("<Entity/>").xpect_eq((None, None));
		// the one-time choice of where this account's bucket is CREATED
		halves(r#"<S3StateBackend region="ap-southeast-2"/>"#)
			.xpect_eq((None, Some("ap-southeast-2".into())));
		// ..and a bucket named instead, which every project sharing it declares
		halves(r#"<S3StateBackend bucket="shared-state"/>"#)
			.xpect_eq((Some("shared-state".into()), None));
	}
}
