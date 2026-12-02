const crypto = require('node:crypto');
const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');

const credentialId = Buffer.from('controlled-test-security-key');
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

const server = http.createServer(async (request, response) => {
  const url = new URL(request.url, origin);
  if (request.method === 'GET' && url.pathname === '/') {
    response.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    response.end(page);
    return;
  }
  if (request.method === 'GET' && url.pathname === '/challenge') {
    const challenge = crypto.randomBytes(32);
    const token = challenge.toString('base64url');
    pendingChallenges.set(token, { challenge, created: Date.now() });
    json(response, 200, {
      challenge: token,
      credentialId: credentialId.toString('base64url'),
      rpId,
    });
    return;
  }
  if (request.method === 'POST' && url.pathname === '/verify') {
    try {
      const body = JSON.parse((await readBody(request)).toString('utf8'));
      const clientData = JSON.parse(Buffer.from(body.clientDataJSON, 'base64url'));
      const challenge = pendingChallenges.get(clientData.challenge);
      pendingChallenges.delete(clientData.challenge);
      if (!challenge || Date.now() - challenge.created > 30000) {
        throw new Error('challenge is absent, expired, or already used');
      }
      if (clientData.type !== 'webauthn.get') throw new Error('wrong ceremony type');
      if (clientData.origin !== origin) throw new Error('wrong origin');
      if (body.credentialId !== credentialId.toString('base64url')) {
        throw new Error('wrong credential ID');
      }
      const authenticatorData = Buffer.from(body.authenticatorData, 'base64url');
      if (authenticatorData.length < 37) throw new Error('short authenticator data');
      const expectedRpHash = crypto.createHash('sha256').update(rpId).digest();
      if (!crypto.timingSafeEqual(authenticatorData.subarray(0, 32), expectedRpHash)) {
        throw new Error('wrong RP ID hash');
      }
      const flags = authenticatorData[32];
      if ((flags & 0x01) === 0) throw new Error('user presence flag is clear');
      if ((flags & 0x04) === 0) throw new Error('user verification flag is clear');
      const clientDataHash = crypto.createHash('sha256')
        .update(Buffer.from(body.clientDataJSON, 'base64url')).digest();
      const signedData = Buffer.concat([authenticatorData, clientDataHash]);
      if (!crypto.verify('sha256', signedData, publicKey,
        Buffer.from(body.signature, 'base64url'))) {
        throw new Error('invalid assertion signature');
      }
      console.log('VERIFIED origin challenge RP-hash UP UV signature');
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
