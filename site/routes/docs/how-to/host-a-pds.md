+++
title = "How to host a PDS"

[RouteMeta]
visibility = "unlisted"
+++

# How to host a PDS

This guide shows you how to run a personal data server, a PDS, for yourself and whoever you invite: the server an account's posts, files and private spaces live on, which every app of the open social network reads and writes. You need a machine that stays on, a domain whose DNS you can edit, and a bucket or a second disk for the copy.

It is one entry, `examples/pds/main.bsx`, and one binary, `beet` with its `pds_host` feature, which [the download for Linux](/docs/crates/beet-cli) has. Nothing in it calls on a service of beet's.

## Install the binary and take the entry

```sh
cargo install --locked beet-cli --features pds_host
```

Copy `examples/pds/main.bsx` into a folder of its own, ie `my-pds/main.bsx`, and run the rest from there, since `data/` and `backups/` are made wherever the server is started.

## Make its three secrets

`PDS_SECRET` seals every account's signing key, `PDS_ROTATION_KEY` is what the server changes its accounts' identities with, and `PDS_PASSWORD_KEYS` is mixed into every password before it is kept, so whoever takes the accounts alone has nothing to guess against. Make each once and keep a copy of all three somewhere else: without the first no account here signs again, without the second none can be moved by this server, and without the third everyone chooses their password again.

```sh
beet vault/keygen
openssl rand -hex 32 | beet secrets/set PDS_SECRET --role=env_var
openssl rand -hex 32 | beet secrets/set PDS_ROTATION_KEY --role=env_var
openssl rand -hex 32 | beet secrets/set PDS_PASSWORD_KEYS --role=env_var
```

They are sealed in `secrets.toml` beside the entry, as the [secrets](/docs/secrets) tutorial explains. To keep the rotation key where no one on the machine can copy it, make an AWS KMS key of spec `ECC_NIST_P256` and usage `SIGN_VERIFY` instead and name its ARN on the declaration: `<PdsService rotation_kms="arn:aws:kms:.."/>`.

## Name it

Point your domain and everything beneath it at the machine, ie an `A` record for `pds.example.com` and one for `*.pds.example.com`, since the network asks each handle's own address whose it is. Then set the address in the entry:

```html
<PdsService url="https://pds.example.com" .. />
```

The server speaks plain http, so put whatever terminates TLS for you in front of it, passing websockets and the `Host` header through. With [Caddy](https://caddyserver.com), its wildcard certificate made through your DNS provider's plugin:

```text
pds.example.com, *.pds.example.com {
	reverse_proxy localhost:8337
}
```

## Keep a copy elsewhere

Everything written is copied to `backups` within a second or two, and nothing is told to the network before its copy is there. A machine that has none of the accounts takes them up from that copy. So the copy, and the files, belong where losing the machine does not lose them. Replace each `<FsStore/>` with a bucket:

```html
<S3Store bx:ref="backups" bucket_name="my-pds-backups" region="us-west-2"/>
<S3Store bx:ref="files" bucket_name="my-pds-files" region="us-west-2"/>
```

Any store that writes on a condition will do for `backups`, S3 and R2 among them. One machine holds the accounts at a time: a second started over the same bucket takes them over, and the first, should it wake, is refused rather than allowed to disagree. A machine whose own disk comes back older than the copy, restored from a snapshot, catches up from the copy as it starts.

## Send mail

A person who gives an address gets back in by it when they forget their password. Name whoever sends your mail already, any provider that takes it over SMTP:

```html
<SmtpMail bx:ref="mail" host="smtp.example.com" user="accounts@pds.example.com" from="accounts@pds.example.com"/>
<PdsService mail=$entity:mail .. />
```

Its password is one more secret, `beet secrets/set SMTP_PASSWORD --role=env_var`. On AWS, `<SesMail from="accounts@pds.example.com" region="us-west-2"/>` in its place takes no password. With no mail declared nothing asks for an address, and you hand out each code yourself: `pds account/code/ada.pds.example.com` for someone who forgot their password, who signs in with it in place of one, and the same with `?for=identity` for a move or a key.

## Serve it

```sh
beet serve
```

The server answers you on a socket of its own, `data/operator.sock`, which only the user running it can open and no reverse proxy passes on. Give yourself a short way to speak to it:

```sh
pds() { curl --silent --show-error --header "Accept: text/markdown" --unix-socket data/operator.sock -X POST "http://pds/$1"; echo; }
```

Then make an invitation, and give it to whoever is to have an account, yourself first:

```sh
pds invite
```

They begin at `https://pds.example.com/account/create`, or from any app that offers to begin an account here. Remove `invite_only` from the entry to let anyone. An account for a program, which has no one to sign in, you begin yourself: `pds account/create/club.pds.example.com`.

## What each person does for themselves

`<PdsPages/>` serves the pages a person uses, wearing whatever layout the router around it has, so yours look as the rest of your site does:

- `/oauth/authorize` is where an app sends them to be let in, saying which app it is and what it asks.
- `/account` lists everything signed in, each ended there, and has their address, their password and a password for any app that cannot send them here. Such a password reads and writes what they publish and signs in as them to any app that asks who they are, a shared list among them, and never opens their private spaces, nor their private messages unless they allow it.
- `/account/reset` is how they get back in. A new password ends every sign in and every app password.

Your own part is `pds account/list`, and `pds "app/approve?.."` for an account with no one to sign in.

They may also hold a key of their own, made on their device from the same page and named ahead of the server's. With it they can undo anything this server does to their identity, or leave once it is gone, which [How to keep your account your own](/docs/how-to/keep-your-account) shows. Nothing at sign up mentions it.

## Tell the network

Name a relay, and the server asks it to read what is written here:

```html
<PdsService relays=["https://bsky.network"] .. />
```

Check that your account is found: `https://pds.example.com/xrpc/com.atproto.server.describeServer` answers, and `https://ada.pds.example.com/.well-known/atproto-did` answers its did.

## Run it

- `pds account/list` lists the accounts, and `pds invite` makes an invitation for one more.
- `pds "account/standing/ada.pds.example.com?to=suspended&reason=.."` holds an account, `takendown` takes it down and `active` restores it. The network is told, and `pds acts` lists what was done and why.
- `pds account/limits/ada.pds.example.com?..` holds one account to limits of its own, and `<PdsService limits={..}/>` every other.
- `pds "?help"` lists every command and what it takes.
- The server itself takes 256 requests at once, set on its `<Route path="serve">`, and holds each account to its limits. How often one address may call is for the proxy in front of it to hold.
- An update is the new binary and a restart: a write under way when the server stops is finished when it starts.

## Host groups

A group is an account several people share, each acting as it within the roles they hold, by the [atmosphere groups](https://atmospheregroups.org/spec/) specification. The server hosts them once its declaration says so:

```html
<PdsService url="https://pds.example.com" .. {GroupHost}/>
```

Found one by naming its first admin, whose own account may be here or on any other server:

```sh
pds "group/create/garden.pds.example.com?founder=ada.example.com&name=Garden%20club"
```

It lets in whoever it invites until an admin changes that, with `beet groups/policy/garden.pds.example.com --join=approval` for whoever a member approves, or `--join=open` for anyone. A group has no password and nobody signs in to it. Where an app asks to act as one, `<PdsPages/>` has the member sign in as themself: here, or at their own server, which tells this one who they are and nothing else. What the app may then do is what Ada's roles allow at each request, so it narrows as they do and ends when Ada leaves, or when she ends it at `/account`, as a member with an account elsewhere does there too. On a server with no pages you let the app in for the member who asked, once you know it was them: `pds "app/approve?account=garden.pds.example.com&member=ada.example.com&request=.."`.

An admin brings a group from another host, or takes one away, with their own sign in:

```sh
beet groups/move/garden.example.com --host=https://pds.example.com --account=ada.example.com
```

Whoever you name, `{GroupHost{founders:["did:plc:.."]}}`, may bring a group here or found one at `/account/create-group`, and with `{GroupHost{open:true}}` anyone may. Everything the group holds moves, its people sign in to it again, and an invitation nobody has taken up comes along where both hosts are beet's. A move that stops partway is finished by running it again.

What a member reports waits in a queue the server keeps for the group's moderators, private to it, and no record of the group's: a page shows it to them with `<ModerationQueue/>`, see [Scenes](/docs/scenes). A group moving to another host of beet's takes it along, and leaves it behind where it moves to any other.

## Move an account in or out

The protocol's own account migration works both ways, so a tool written for any PDS moves an account here and away. The one thing such a tool may leave behind is the files of a person's private spaces, which it is told nothing of: beet's own [`account/move`](/docs/how-to/keep-your-account) asks for each space's list and carries them. The code a move asks for is sent to the person, or comes from you where the server sends no mail.
