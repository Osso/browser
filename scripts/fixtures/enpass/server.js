// Serve Browser's fixture pages on the same origin as Enpass's test RP.
// The RP still issues challenges and verifies responses in memory.
'use strict';

const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const rp = require(process.argv[2]);
const pages = new Map([
  ['/', readFileSync(join(__dirname, 'platform.html'))],
  ['/agent-passkey.html', readFileSync(join(__dirname, 'agent-passkey.html'))],
]);
const port = Number(process.env.PORT);

// Listen on the RP's own server: it reads its origin from its bound address.
const [handleCeremony] = rp.listeners('request');
rp.removeAllListeners('request');
rp.on('request', (request, response) => {
  if (request.method === 'GET') {
    const page = pages.get(request.url);
    if (page) {
      response.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      response.end(page);
      return;
    }
    if (request.url === '/rp-sign-in.html') request.url = '/';
  }
  handleCeremony(request, response);
});
rp.listen(port, '127.0.0.1', () => console.log(`test RP on http://localhost:${port}`));
