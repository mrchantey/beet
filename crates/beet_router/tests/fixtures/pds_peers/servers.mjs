// What a PDS of beet's is tested against, none of it beet's: the did directory
// on 2582, Bluesky's PDS on 2583, and on 2584 what that one would have mailed.
// `just test-pds-peers` runs it beside Bluesky's relay on 2470.
//
//     node servers.mjs <an empty directory for the PDS's data>
import { Secp256k1Keypair } from '@atproto/crypto'
import { PDS } from '@atproto/pds'
import * as plc from '@did-plc/server'
import fs from 'node:fs'
import http from 'node:http'

const data = process.argv[2]
const { PlcServer, Database } = plc.PlcServer ? plc : plc.default
await PlcServer.create({ db: Database.mock(), port: 2582 }).start()

const rotation = await Secp256k1Keypair.create({ exportable: true })
for (const folder of ['rows', 'files']) {
	fs.mkdirSync(`${data}/${folder}`, { recursive: true })
}
const pds = await PDS.fromEnv({
	devMode: true,
	disableSsrfProtection: true,
	hostname: 'localhost',
	port: 2583,
	dataDirectory: `${data}/rows`,
	blobstoreDiskLocation: `${data}/files`,
	didPlcUrl: 'http://localhost:2582',
	serviceHandleDomains: ['.peer.test'],
	inviteRequired: false,
	adminPassword: 'admin',
	jwtSecret: 'j'.repeat(32),
	plcRotationKeyK256PrivateKeyHex: Buffer.from(
		await rotation.export()
	).toString('hex'),
	bskyAppViewUrl: 'https://appview.invalid',
	bskyAppViewDid: 'did:example:invalid',
	logEnabled: false,
})
await pds.start()

// the code last mailed to `/<did>`
http.createServer(async (request, response) => {
	const row = await pds.ctx.accountManager.db.db
		.selectFrom('email_token')
		.selectAll()
		.where('purpose', '=', 'plc_operation')
		.where('did', '=', request.url.slice(1))
		.executeTakeFirst()
	response.statusCode = row ? 200 : 404
	response.end(row?.token)
}).listen(2584)
console.log('ready')
