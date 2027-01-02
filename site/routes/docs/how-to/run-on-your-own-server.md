+++
title = "How to run your project on your own server"
description = "Take a project you have built onto a small Linux server of your own: a service that comes back after a reboot, a copy kept at home, HTTPS in front, and no cloud account."

[RouteMeta]
visibility = "unlisted"
+++

# How to run your project on your own server

This guide shows you how to take a project you have built, ie the list from [share a list between devices](/docs/how-to/shared-list), off your laptop and onto a small Linux server of your own: served to your network, kept running across a reboot, copied somewhere safe, and put behind HTTPS. Nothing here needs a cloud account, a domain or a certificate authority.

You need a Linux machine you reach over `ssh`, and the `beet` binary on it, which [the download for Linux](/docs/crates/beet-cli) gives. Most steps run on the server; the backup and restore run from your own machine, and say so. The project is a folder with a `main.bsx`, which keeps what people save under `.records` beside it.

## Give it a user of its own

Run the server as a user that owns nothing else, so a fault in it reaches only its own files. Make the user, put the binary where the system finds it, and copy your project into the user's home:

```sh
sudo useradd --system --create-home --home-dir /srv/bugs --shell /usr/sbin/nologin bugs
sudo chmod 700 /srv/bugs
sudo install -m755 beet /usr/local/bin/beet
sudo cp -r bugs /srv/bugs/bugs            # your project folder
sudo chown -R bugs:bugs /srv/bugs/bugs
```

`700` on the home keeps it readable by `bugs` alone, so `.records`, which holds everything people save in the clear, is read by no other user on the machine. The copy runs as you, since a system user cannot read your home, then hands the files to `bugs`.

## Run it as a service

A service keeps the server running and brings it back after a reboot. Write this unit, which runs `beet` as `bugs`, answering its own machine alone, and confined to its own folder:

```ini
# /etc/systemd/system/bugs.service
[Unit]
Description=Broken things, a shared list
After=network-online.target
Wants=network-online.target

[Service]
User=bugs
Group=bugs
WorkingDirectory=/srv/bugs/bugs
ExecStart=/usr/local/bin/beet --server=http
Restart=on-failure
ProtectSystem=strict
ReadWritePaths=/srv/bugs/bugs
ProtectHome=true
NoNewPrivileges=true

[Install]
WantedBy=multi-user.target
```

```sh
sudo systemctl enable --now bugs
systemctl status bugs
curl http://127.0.0.1:8080/
```

`enable` is what brings it back after a reboot, and the `curl` shows it answering on the machine itself. `ProtectSystem=strict` with one `ReadWritePaths` keeps the service able to write only its own folder. The server answers its own machine alone, so reaching it from another device is a deliberate next step, and which one depends on whether you want a password:

- On a trusted home network, to let everyone on it read and change the list with no password, add `--host=0.0.0.0` to the `ExecStart` line and reload with `sudo systemctl daemon-reload && sudo systemctl restart bugs`. The status line then names the address to open from a phone, ie `http://192.168.1.20:8080`, and what they send is in the clear, which suits a home and not a cafe. If a device waits and gets nothing, a firewall on the server is the usual reason. [Share a list between devices](/docs/how-to/shared-list) is that setup in full.
- To reach it from anywhere, or to let in only people you choose, leave it answering its own machine alone and put a reverse proxy in front, next.

## Put HTTPS and a password in front

To reach the list from beyond a trusted home network, or to let in only people you choose, put a reverse proxy in front to terminate TLS, and a shared password on it. beet already answers its own machine alone, which is where the proxy reaches it, and needs nothing told to it so long as the proxy passes the `Host` header and websockets through. If you opened it to a network with `--host=0.0.0.0`, take that back off the `ExecStart` line and reload, so the proxy is the only door.

Make a certificate on the spot, in a folder of its own, with your server's own address inside it so a browser opening it by address is satisfied. With no domain it is self-signed, so browsers warn once and you accept it; a certificate an authority signs needs a domain, which [how to host a PDS](/docs/how-to/host-a-pds) covers. The password line sets the shared password, which `openssl passwd` asks you to type.

```sh
sudo install -d /etc/bugs-tls
sudo openssl req -x509 -newkey rsa:2048 -nodes -days 365 \
  -keyout /etc/bugs-tls/key.pem -out /etc/bugs-tls/cert.pem \
  -subj "/CN=$(hostname)" -addext "subjectAltName=IP:$(hostname -I | awk '{print $1}')"
sudo sh -c 'printf "team:%s\n" "$(openssl passwd -apr1)" > /etc/bugs-tls/passwd'
sudo chown root:www-data /etc/bugs-tls/key.pem /etc/bugs-tls/passwd
sudo chmod 640 /etc/bugs-tls/key.pem /etc/bugs-tls/passwd
```

The key and the password file are then readable by root and nginx alone (`www-data` is nginx's user on Debian and Ubuntu). Write the [nginx](https://nginx.org) site:

```nginx
# /etc/nginx/sites-enabled/bugs
map $http_upgrade $connection_upgrade { default upgrade; '' close; }
server {
  listen 443 ssl;
  ssl_certificate     /etc/bugs-tls/cert.pem;
  ssl_certificate_key /etc/bugs-tls/key.pem;
  auth_basic "Broken things";
  auth_basic_user_file /etc/bugs-tls/passwd;
  location / {
    proxy_pass http://127.0.0.1:8080;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-Proto https;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection $connection_upgrade;
  }
}
```

If nginx came with a default site, remove it so nothing answers unencrypted, then test and reload:

```sh
sudo rm -f /etc/nginx/sites-enabled/default
sudo nginx -t && sudo systemctl reload nginx
```

The proxy on 443 is now the only way in. From another machine, `https://your-server/` asks for the password and `http://your-server:8080/` refuses to connect. Everyone shares the one password, so this gates who reaches the list, not who did what within it. To tell people apart, each needs an account, which is [a good deal more to set up](#who-can-reach-it).

## Keep a copy at home

Everything people save is under `.records`, plain readable JSON. The service user owns it, so read it with `sudo`. From your own machine, where `you@your-server` is its ssh login, have the server pack the copy into your home there, fetch it, and remove it:

```sh
mkdir -p ~/backups
ssh -t you@your-server 'sudo tar czf ~/bugs-records.tgz -C /srv/bugs/bugs .records && sudo chown "$USER" ~/bugs-records.tgz'
scp you@your-server:bugs-records.tgz ~/backups/bugs-$(date +%F).tgz
ssh you@your-server 'rm bugs-records.tgz'
chmod 600 ~/backups/bugs-$(date +%F).tgz
tar tzf ~/backups/bugs-$(date +%F).tgz
```

The `-t` lets `sudo` ask for your password. The archive is written to a file and fetched with `scp`, never streamed back through the terminal, which would quietly corrupt it. The last line lists what the copy holds, since a backup nobody has opened is not yet one. You can take it while people are saving, each save lands in one write, so the copy catches every save made up to the moment and never half of one. That copy is everything people wrote, unsealed, so keep it as you would your own letters, readable by you alone, off the server and off anything you serve.

## Bring it back on another machine

Set the new machine up as above, with the project but no `.records` yet. From your own machine, send the copy up, then stop the service, unpack it, hand it to the service user, start again, and remove the copy from the server:

```sh
scp ~/backups/bugs-2027-01-02.tgz you@your-server:bugs-records.tgz
ssh -t you@your-server 'sudo systemctl stop bugs && sudo tar xzf bugs-records.tgz -C /srv/bugs/bugs && sudo chown -R bugs:bugs /srv/bugs/bugs/.records && sudo systemctl start bugs && rm bugs-records.tgz'
```

Everything in the copy is there again. Whatever was saved between the copy and the loss is not, so copy as often as you would mind losing.

## Put a newer Beet in

An update is the new binary and a restart. Your data is under `.records`, nowhere near the binary, so a swap never touches it:

```sh
sudo install -m755 beet /usr/local/bin/beet
sudo systemctl restart bugs
```

A save in flight as the service stops is finished when it starts again, and a restart with people using it is away for about a second.

## Who can reach it

`read`, `create` and `set` on your `<Collection>` say `anyone`, so the list is open to whoever reaches it. The password above gates the whole list for a known few who share it, which is as far as a plain box goes today without more.

To let people in as themselves, each keeping their own account, needs atproto accounts and a collection kept under an account or a group, which [Scenes](/docs/scenes#who-a-list-is-for) covers. Hosting those accounts yourself, [on your own server](/docs/how-to/host-a-pds), registers each person's identity in the network's public directory, so it asks the server for the internet and a domain of its own. A server meant to touch no network beyond your own cannot keep accounts this way yet.
