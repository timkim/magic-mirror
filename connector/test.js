// Tests for the connector: run `node connector/test.js`. A stand-in for the app listens on a
// free port; the connector is started as Claude desktop would start it.
'use strict';
const http = require('node:http');
const { spawn } = require('node:child_process');
const path = require('node:path');
const assert = require('node:assert');

function fakeApp() {
  const seen = [];
  let sessions = 0;
  let known = new Set();
  const server = http.createServer((req, res) => {
    let body = '';
    req.on('data', (c) => (body += c));
    req.on('end', () => {
      const msg = JSON.parse(body);
      const sid = req.headers['mcp-session-id'];
      seen.push({ method: msg.method, sid, params: msg.params });
      if (msg.method === 'initialize') {
        const s = 's' + ++sessions; known.add(s);
        res.writeHead(200, { 'Content-Type': 'application/json', 'Mcp-Session-Id': s });
        return res.end(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { protocolVersion: '2025-06-18', capabilities: { tools: {} }, serverInfo: { name: 'magic-mirror' } } }));
      }
      if (msg.id === undefined) { res.writeHead(202); return res.end(); }
      if (!known.has(sid)) { res.writeHead(404); return res.end(); }
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (msg.method === 'tools/list') return res.end(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { tools: [{ name: 'live_tool', description: 'from the running app', inputSchema: { type: 'object' } }] } }));
      if (msg.method === 'tools/call') return res.end(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { content: [{ type: 'text', text: 'did ' + msg.params.name }, { type: 'image', data: 'AAAA', mimeType: 'image/png' }] } }));
      res.end(JSON.stringify({ jsonrpc: '2.0', id: msg.id, error: { code: -32601, message: 'no' } }));
    });
  });
  return { server, seen, forget: () => (known = new Set()) };
}

function connector(port) {
  const child = spawn(process.execPath, [path.join(__dirname, 'server', 'index.js')], { env: { ...process.env, MAGIC_MIRROR_ADDRESS: `http://127.0.0.1:${port}/mcp` } });
  let buf = ''; const lines = []; const waiters = [];
  child.stdout.on('data', (c) => {
    buf += c;
    for (let i; (i = buf.indexOf('\n')) >= 0; buf = buf.slice(i + 1)) { const l = buf.slice(0, i); lines.push(l); const w = waiters.shift(); if (w) w(JSON.parse(l)); }
  });
  const ask = (msg) => new Promise((resolve) => { waiters.push(resolve); child.stdin.write(JSON.stringify(msg) + '\n'); });
  return { child, ask, lines, raw: (s) => new Promise((resolve) => { waiters.push(resolve); child.stdin.write(s + '\n'); }), tell: (msg) => child.stdin.write(JSON.stringify(msg) + '\n') };
}

(async () => {
  const snapshot = require('./server/tools.json');
  // 1. The app is closed: the connector still starts, lists its own copy of the tools, and says so on a call.
  const closedPort = await new Promise((r) => { const s = http.createServer(); s.listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => r(p)); }); });
  let c = connector(closedPort);
  let a = await c.ask({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2025-06-18', clientInfo: { name: 'claude-desktop', version: '9' } } });
  assert.equal(a.result.protocolVersion, '2025-06-18'); assert.equal(a.result.serverInfo.name, 'magic-mirror'); assert.ok(a.result.instructions.length > 20);
  c.tell({ jsonrpc: '2.0', method: 'notifications/initialized' });
  a = await c.ask({ jsonrpc: '2.0', id: 2, method: 'tools/list' });
  assert.deepEqual(a.result.tools.map((t) => t.name), snapshot.tools.map((t) => t.name));
  a = await c.ask({ jsonrpc: '2.0', id: 3, method: 'tools/call', params: { name: 'get_scene', arguments: {} } });
  assert.equal(a.result.isError, true); assert.match(a.result.content[0].text, /isn't answering/);
  a = await c.ask({ jsonrpc: '2.0', id: 4, method: 'ping' }); assert.deepEqual(a.result, {});
  a = await c.ask({ jsonrpc: '2.0', id: 5, method: 'nope' }); assert.equal(a.error.code, -32601);
  a = await c.raw('{not json'); assert.equal(a.error.code, -32700);
  a = await c.ask({ jsonrpc: '2.0', id: 6, method: 'initialize', params: { protocolVersion: '1999-01-01' } }); assert.equal(a.result.protocolVersion, '2025-11-25');
  assert.equal(c.lines.length, 7, 'a notification gets no answer, and nothing else is written to stdout');
  for (const l of c.lines) JSON.parse(l);
  c.child.stdin.end();

  // 2. The app is open: calls go through with a session and the Claude app's name; pictures come back whole.
  const app = fakeApp();
  await new Promise((r) => app.server.listen(0, '127.0.0.1', r));
  c = connector(app.server.address().port);
  await c.ask({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2025-03-26', clientInfo: { name: 'claude-desktop', version: '9' } } });
  a = await c.ask({ jsonrpc: '2.0', id: 2, method: 'tools/list' });
  assert.deepEqual(a.result.tools.map((t) => t.name), ['live_tool'], 'the running app\'s own list wins');
  a = await c.ask({ jsonrpc: '2.0', id: 'x', method: 'tools/call', params: { name: 'render_preview', arguments: {} } });
  assert.equal(a.id, 'x'); assert.equal(a.result.content[0].text, 'did render_preview'); assert.equal(a.result.content[1].data, 'AAAA');
  const hello = app.seen.find((s) => s.method === 'initialize');
  assert.equal(hello.params.clientInfo.name, 'claude-desktop');
  assert.equal(app.seen.filter((s) => s.method === 'tools/call')[0].sid, 's1');
  // 3. The app was restarted (it has forgotten the session): the connector says hello again and the call still works.
  app.forget();
  a = await c.ask({ jsonrpc: '2.0', id: 3, method: 'tools/call', params: { name: 'get_scene', arguments: {} } });
  assert.equal(a.result.content[0].text, 'did get_scene');
  assert.equal(app.seen.filter((s) => s.method === 'initialize').length, 2);
  // 4. The app closes: the next call says so, and the connector keeps running.
  await new Promise((r) => { app.server.closeAllConnections(); app.server.close(r); });
  a = await c.ask({ jsonrpc: '2.0', id: 4, method: 'tools/call', params: { name: 'get_scene', arguments: {} } });
  assert.equal(a.result.isError, true);
  a = await c.ask({ jsonrpc: '2.0', id: 5, method: 'ping' }); assert.deepEqual(a.result, {});
  c.child.stdin.end();
  console.log('connector tests passed');
})().catch((e) => { console.error(e); process.exit(1); });
