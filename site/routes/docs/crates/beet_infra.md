+++
title = "beet_infra"

[RouteMeta]
visibility = "unlisted"
+++

# beet_infra

`beet_infra` extends the "everything is an entity" idea all the way out to the cloud. Infrastructure is declared as Bevy entities and exported to Terraform/OpenTofu JSON, so a package can plan, deploy and destroy the resources it runs on, all from within the same world that describes the software itself.

Building on [OpenTofu](https://opentofu.org) means beet does not reinvent the deploy engine; it provides the modelling layer above it. The crate is organised around a few concerns:

- `terra` builds and exports the OpenTofu JSON configuration.
- `bindings` ships pre-generated typed bindings for common providers, with a `bindings_generator` to derive new ones from a provider schema.
- the `deploy` feature adds actions for the full lifecycle: validate, plan, deploy, watch, show and destroy.

A deploy publishes a version: the package is compiled, released at the version its changes require and published into its stage's package store, a bucket laid out as the account's public repo, and every compute (a Lightsail box, a Lambda function, a Fargate task, a Cloudflare Worker) runs the release that store serves, pinned to its content id, so a rollback is the store moving back to an older release that is still there. The deploy examples (`lambda`, `fargate`, `lightsail`) stand `examples/beetmania` up on AWS this way, so the package and the infrastructure it lands on are described in the same language.

Beyond the generic blocks, the `mail` feature carries a complete self-hosted mail stack: `MailDomainBlock` declares a mail domain end to end (every record that makes it deliverable, and the sending identity behind it), `StalwartBlock` declares the box, and the deploy actions beside them mint keys, set reverse DNS, configure the running mail server over its own API, publish the MTA-STS policy, probe delivery in both directions, audit the DNS zone, and keep an off-account cold copy (`R2BucketBlock`, in the other vendor's account, read back on every deploy and restorable by the drill).

Outbound is provider-agnostic by composition rather than by configuration: a relay is a component spread onto the domain (or onto an ancestor, so a whole stack inherits one), and with none the box delivers straight to each recipient's MX. `SesRelay` buys Amazon's reputation at the cost of a sending identity per domain and one static SMTP credential; `ComailRelay` rides an atproto identity through [comail](https://comail.at), which the deploy verifies rather than provisions because enrolment is OAuth-gated by design. Each arm keeps its own knobs, and the sovereign DKIM key every domain signs with is published in all three, which is what makes the relay replaceable rather than a dependency.

[Self-hosted mail](/docs/mail) walks the whole path, including the parts that are a human in a console rather than a beet action.
