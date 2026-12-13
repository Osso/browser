// Serve the platform page on the same origin as Enpass's test RP. The RP
// still issues the challenges and verifies both ceremonies in memory.
'use strict';

const { readFileSync } = require('node:fs');
const { createServer } = require('node:http');
const { join } = require('node:path');
const rp = require(process.argv[2]);
const page = readFileSync(join(__dirname, 'platform.html'));
const port = Number(process.env.PORT);

const server = createServer((request, response) => {
  if (request.method === 'GET' && request.url === '/') {
    response.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    response.end(page);
    return;
  }
  rp.emit('request', request, response);
});
server.listen(port, '127.0.0.1', () => console.log(`test RP on http://localhost:${port}`));
