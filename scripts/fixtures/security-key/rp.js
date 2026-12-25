const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');

const { privateKey, publicKey } = crypto.generateKeyPairSync('ec', {
  namedCurve: 'prime256v1',
});
const keyPath = process.env.BROWSER_SECURITY_KEY_PRIVATE_KEY;
const publicKeyPath = process.env.BROWSER_SECURITY_KEY_PUBLIC_KEY;
if (!keyPath || !publicKeyPath) throw new Error('fixture key paths are required');
fs.writeFileSync(keyPath, privateKey.export({ type: 'pkcs8', format: 'pem' }), {
  mode: 0o600,
});
fs.writeFileSync(publicKeyPath, publicKey.export({ type: 'spki', format: 'pem' }));
const origin = process.env.BROWSER_SECURITY_KEY_ORIGIN;
if (!origin) throw new Error('BROWSER_SECURITY_KEY_ORIGIN is required');
const rpId = new URL(origin).hostname;
const pendingChallenges = new Map();
const page = fs.readFileSync(path.join(__dirname, 'security-key.html'));
const existing = {
  id: Buffer.from('controlled-test-security-key').toString('base64url'),
  publicKey,
};
const u2f = { id: Buffer.from('u2f-test-security-key').toString('base64url'), publicKey };
let registered;

function json(response, status, value) {
  response.writeHead(status, {
    'Content-Type': 'application/json',
    'Cache-Control': 'no-store',
  });
  response.end(JSON.stringify(value));
}

function readBody(request) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    request.on('data', (chunk) => chunks.push(chunk));
    request.on('end', () => resolve(Buffer.concat(chunks)));
    request.on('error', reject);
  });
}

function issueChallenge(response, mode) {
  const challenge = crypto.randomBytes(32).toString('base64url');
  const credentials = { '?registered': registered, '?u2f': u2f, '?existing': existing, '?create': existing };
  const credential = credentials[mode];
  if (!credential) return json(response, 400, { error: 'registration required' });
  const type = mode === '?create' ? 'webauthn.create' : 'webauthn.get';
  pendingChallenges.set(challenge, { type, credential, created: Date.now() });
  json(response, 200, { challenge, credentialId: credential.id, u2fId: u2f.id, rpId });
}

function consumeChallenge(clientData) {
  const challenge = pendingChallenges.get(clientData.challenge);
  pendingChallenges.delete(clientData.challenge);
  if (!challenge || Date.now() - challenge.created > 30000) {
    throw new Error('challenge is absent, expired, or already used');
  }
  assert.equal(clientData.type, challenge.type, 'wrong ceremony type');
  assert.equal(clientData.origin, origin, 'wrong origin');
  return challenge;
}

function verifyAuthenticatorData(data, signedFor) {
  assert.ok(data.length >= 37, 'short authenticator data');
  const expectedRpHash = crypto.createHash('sha256').update(signedFor).digest();
  assert.ok(crypto.timingSafeEqual(data.subarray(0, 32), expectedRpHash), 'wrong RP ID hash');
  assert.ok(data[32] & 0x01, 'user presence flag is clear');
  assert.ok(data[32] & 0x04, 'user verification flag is clear');
}

// Match all three CBOR entries in any order. This fixture's authData is 160 bytes.
function verifyNoneAttestation(object, data) {
  const entries = [
    Buffer.from('\x63fmt\x64none', 'latin1'),
    Buffer.from('\x67attStmt\xa0', 'latin1'),
    Buffer.concat([Buffer.from('\x68authData\x58', 'latin1'), Buffer.of(data.length), data]),
  ];
  assert.equal(object[0], 0xa3, 'expected three attestation fields');
  let offset = 1;
  while (entries.length) {
    const index = entries.findIndex((entry) =>
      object.subarray(offset, offset + entry.length).equals(entry)
    );
    assert.notEqual(
      index,
      -1,
      'expected none attestation with empty statement and matching authData',
    );
    offset += entries.splice(index, 1)[0].length;
  }
  assert.equal(offset, object.length, 'trailing attestation bytes');
}

function verifyAttestedKey(data, id, key) {
  assert.equal(data[32], 0x45, 'expected UP, UV and AT flags');
  assert.deepEqual(data.subarray(33, 53), Buffer.alloc(20), 'expected zero counter and AAGUID');
  assert.equal(data.readUInt16BE(53), id.length, 'wrong attested ID length');
  assert.deepEqual(data.subarray(55, 55 + id.length), id, 'wrong attested ID');
  const { x, y } = key.export({ format: 'jwk' });
  // COSE_Key: EC2, ES256, P-256, then the two 32-byte coordinates from the DER key.
  const cose = Buffer.concat([
    Buffer.from('a5010203262001215820', 'hex'),
    Buffer.from(x, 'base64url'),
    Buffer.from('225820', 'hex'),
    Buffer.from(y, 'base64url'),
  ]);
  assert.deepEqual(data.subarray(55 + id.length), cose, 'wrong attested ES256 key');
}

function verifyRegistration(body, data) {
  assert.equal(body.type, 'public-key');
  assert.equal(body.attachment, 'cross-platform');
  assert.equal(body.resident, true, 'expected credProps.rk');
  assert.deepEqual(body.transports, ['usb']);
  assert.equal(body.algorithm, -7, 'expected ES256');
  assert.equal(body.id, body.credentialId, 'id differs from rawId');
  const id = Buffer.from(body.credentialId, 'base64url');
  assert.equal(id.toString(), 'registered-test-security-key', 'unexpected registered ID');
  const der = Buffer.from(body.publicKey, 'base64url');
  assert.deepEqual(der, publicKey.export({ type: 'spki', format: 'der' }), 'wrong public key DER');
  const key = crypto.createPublicKey({ key: der, type: 'spki', format: 'der' });
  verifyAttestedKey(data, id, key);
  verifyNoneAttestation(Buffer.from(body.attestationObject, 'base64url'), data);
  return { id: body.credentialId, publicKey: key };
}

function verifyAssertion(body, data, clientBytes, credential) {
  assert.equal(body.credentialId, credential.id, 'wrong credential ID');
  const clientDataHash = crypto.createHash('sha256').update(clientBytes).digest();
  const signedData = Buffer.concat([data, clientDataHash]);
  const signature = Buffer.from(body.signature, 'base64url');
  assert.ok(
    crypto.verify('sha256', signedData, credential.publicKey, signature),
    'invalid assertion signature',
  );
}

function acceptCeremony(body) {
  const clientBytes = Buffer.from(body.clientDataJSON, 'base64url');
  const { type, credential } = consumeChallenge(JSON.parse(clientBytes));
  const data = Buffer.from(body.authenticatorData, 'base64url');
  assert.equal(body.appid, credential === u2f ? true : undefined, 'wrong appid result');
  verifyAuthenticatorData(data, credential === u2f ? origin : rpId);
  if (type === 'webauthn.create') {
    registered = verifyRegistration(body, data);
    console.log('REGISTERED origin challenge RP-hash UP UV AT none ES256 DER usb credProps.rk');
    return;
  }
  verifyAssertion(body, data, clientBytes, credential);
  const kind = new Map([[existing, ''], [u2f, ' AppID']]).get(credential) ?? ' registered';
  const label = `VERIFIED${kind}`;
  console.log(`${label} origin challenge RP-hash UP UV signature`);
}

const server = http.createServer(async (request, response) => {
  const url = new URL(request.url, origin);
  if (request.method === 'GET' && url.pathname === '/') {
    response.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    response.end(page);
    return;
  }
  if (request.method === 'GET' && url.pathname === '/framed') {
    response.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    response.end('<title>Security key test RP</title><iframe src="/?appid" width="900" height="400"></iframe>');
    return;
  }
  if (request.method === 'GET' && url.pathname === '/challenge') {
    issueChallenge(response, url.search);
    return;
  }
  if (request.method === 'POST' && url.pathname === '/verify') {
    try {
      acceptCeremony(JSON.parse(await readBody(request)));
      json(response, 200, { verified: true });
    } catch (error) {
      console.log(`REJECTED ${error.message}`);
      json(response, 400, { verified: false, error: error.message });
    }
    return;
  }
  response.writeHead(404);
  response.end();
});

server.listen(Number(process.env.PORT), '127.0.0.1', () => {
  const { port } = server.address();
  console.log(`security-key RP on ${port}`);
});
