// The world `just test-group-host` runs beet against: the reference PDS, its
// PLC directory and Bluesky's group host, by the host's own harness, each on
// this machine alone, with throwaway accounts and Alice's group `riders`.
//
//   node world.mjs <group-host checkout> <its console> <where to write the world>
//
// Writes where everything is as JSON once it is up, and serves `approver`: a
// POST of `{ url, name }` opens an authorization page in a browser as that
// person and approves it, the one part of a sign in that is a person's.
// Everything stops as stdin closes.

import { writeFileSync, readFileSync, readdirSync, accessSync } from 'node:fs';
import { createServer } from 'node:http';
import { join, resolve } from 'node:path';
import { chromium } from 'playwright-core';

const [checkout, web, out] = process.argv.slice(2).map((path) => resolve(path));
process.env.GROUP_HOST_DEV_ENV ??= resolve('node_modules/@atproto/dev-env');
const { start, tlsFront, resolving } = await import(join(checkout, 'harness/world.mjs'));

const world = await start({ accounts: ['alice', 'bob', 'carol'], front: tlsFront, web });
const { net } = world;

const xrpc = async (method, body, token) => {
  const res = await fetch(`${net.pds}/xrpc/${method}`, {
    method: 'POST',
    headers: {
      'content-type': 'application/json',
      ...(token && { authorization: `Bearer ${token}` })
    },
    body: JSON.stringify(body)
  });
  if (!res.ok) throw new Error(`${method}: ${await res.text()}`);
  return res.json();
};

// The PDS grants what a sign in asks for only by lexicons it can read, all of
// them from one account here. The harness publishes the groups' spaces, all its
// own apps ask by, and beet asks by the groups' permission sets and by the
// space its packages are kept in.
{
  const lexicons = join(checkout, 'lexicons/org/atgrp');
  const session = await xrpc('com.atproto.server.createSession', {
    identifier: 'lexicons.test',
    password: 'password'
  });
  const sets = readdirSync(lexicons)
    .filter((file) => file.endsWith('.json'))
    .map((file) => JSON.parse(readFileSync(join(lexicons, file), 'utf8')))
    .filter((doc) => doc.defs?.main?.type === 'permission-set');
  const packages = {
    lexicon: 1,
    id: 'org.beet.space.package',
    defs: {
      main: { type: 'space', key: 'any', title: 'Beet package', collections: ['org.beet.release'] }
    }
  };
  for (const doc of [...sets, packages]) {
    await xrpc(
      'com.atproto.repo.createRecord',
      {
        repo: session.did,
        collection: 'com.atproto.lexicon.schema',
        rkey: doc.id,
        validate: false,
        record: { $type: 'com.atproto.lexicon.schema', ...doc }
      },
      session.accessJwt
    );
  }
}

/// The first Chromium on this machine.
const executablePath = [
  '/opt/pw-browsers/chromium',
  ...process.env.PATH.split(':').flatMap((dir) =>
    ['chromium', 'chromium-browser', 'google-chrome-stable', 'google-chrome'].map((name) =>
      join(dir, name)
    )
  )
].find((path) => {
  try {
    accessSync(path);
    return true;
  } catch {
    return false;
  }
});
if (!executablePath) throw new Error('signing in needs a Chromium on the PATH');
const browser = await chromium.launch({
  executablePath,
  args: ['--no-sandbox', resolving]
});

/// Signs in as `name` on their PDS's own page and approves what it asks.
const approveOnPds = async (page, name) => {
  await page.getByRole('textbox', { name: 'Password' }).fill('password');
  await page.getByRole('button', { name: 'Sign in' }).click();
  await page.getByRole('button', { name: /^(accept|authorize|allow)$/i }).click();
};

/// Opens `url` as `name` and approves it: a person's own on their PDS's page,
/// a group's on its host's console, where its member signs in first.
const approve = async (url, name) => {
  const context = await browser.newContext({ ignoreHTTPSErrors: true });
  const page = await context.newPage();
  page.setDefaultTimeout(30_000);
  try {
    await page.goto(url);
    // refused before any page was shown, the app told why
    if (new URL(page.url()).hostname === '127.0.0.1') return;
    if (new URL(page.url()).origin !== new URL(net.pds).origin) {
      await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
      const asked = page.url();
      const signIn = page.getByRole('button', { name: 'Sign in' }).first();
      await signIn.click();
      const handle = page
        .getByRole('dialog', { name: 'Sign in with your Atmosphere account' })
        .getByRole('combobox', { name: 'Handle' });
      await handle.fill(`${name}.test`);
      await handle.press('Enter');
      await page.waitForURL((at) => at.origin === new URL(net.pds).origin);
      await approveOnPds(page, name);
      await page.waitForURL(asked);
      await page.getByRole('button', { name: /^Sign it in as / }).click();
    } else {
      await approveOnPds(page, name);
    }
    // back at the app that asked
    await page.waitForURL((at) => at.hostname === '127.0.0.1');
    await page.waitForLoadState();
  } catch (err) {
    const text = await page.locator('body').innerText().catch(() => '');
    throw new Error(`${page.url()}\n${text}\n${err}`);
  } finally {
    await context.close();
  }
};

const approver = createServer(async (req, res) => {
  let body = '';
  for await (const chunk of req) body += chunk;
  try {
    const { url, name } = JSON.parse(body);
    await approve(url, name);
    res.writeHead(200).end();
  } catch (err) {
    console.error(err);
    res.writeHead(500).end(String(err));
  }
});
await new Promise((done) => approver.listen(0, '127.0.0.1', done));

const did = (name) => net.accounts.find((it) => it.handle === `${name}.test`).did;
writeFileSync(
  out,
  JSON.stringify({
    plc: net.plc,
    pds: net.pds,
    host: world.host,
    approver: `http://127.0.0.1:${approver.address().port}`,
    alice: did('alice'),
    bob: did('bob'),
    carol: did('carol'),
    riders: world.riders
  })
);
console.log('the world is up');

const stop = async () => {
  approver.close();
  await browser.close();
  world.stop();
  process.exit(0);
};
process.stdin.on('end', stop);
process.stdin.on('close', stop);
process.stdin.resume();
