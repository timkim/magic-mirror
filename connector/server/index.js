#!/usr/bin/env node
// Magic Mirror connector for Claude desktop.
//
// Claude desktop starts this script and talks MCP to it over stdin/stdout. The script passes
// tool calls on to the Magic Mirror app running on this computer (http://127.0.0.1:8791/mcp).
// It has no dependencies beyond Node itself.
//
// It also answers when Magic Mirror is closed: Claude desktop asks for the tool list once, when
// it starts, usually before the app is open. The list then comes from tools.json (a copy taken
// from the app when this connector was built); a tool call made while the app is closed comes
// back as a plain "Magic Mirror isn't open" result.
'use strict';
const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');
const readline = require('node:readline');

const ADDRESS = process.env.MAGIC_MIRROR_ADDRESS || 'http://127.0.0.1:8791/mcp';
const CALL_TIMEOUT_MS = 10 * 60 * 1000;       // renders and big files take a while
const QUICK_TIMEOUT_MS = 3000;                // asking a running app for its tool list
const VERSIONS = ['2025-11-25', '2025-06-18', '2025-03-26', '2024-11-05'];
const NOT_OPEN = "Magic Mirror isn't answering on this computer. Either it isn't open, or \"Claude apps\" is switched off in its History panel. Ask the user to start Magic Mirror (and tick \"Claude apps\"), then try again.";

const snapshot = JSON.parse(fs.readFileSync(path.join(__dirname, 'tools.json'), 'utf8'));
let clientInfo = { name: 'claude-desktop', version: '' };
let session = null;                           // the app's Mcp-Session-Id, once it has given one
let nextId = 1;

const log = (...a) => process.stderr.write('[magic-mirror] ' + a.join(' ') + '\n');
const send = (msg) => process.stdout.write(JSON.stringify(msg) + '\n');
const result = (id, r) => send({ jsonrpc: '2.0', id, result: r });
const error = (id, code, message) => send({ jsonrpc: '2.0', id, error: { code, message } });

/** One POST to the app. Resolves {status, session, body}; rejects when the app can't be reached. */
function post(message, timeoutMs) {
  return new Promise((resolve, reject) => {
    const data = JSON.stringify(message);
    // The bridge header makes the app answer 404 for a session it didn't issue (it was restarted),
    // so the connector can say hello again instead of running the call under no name.
    const headers = { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', 'Content-Length': Buffer.byteLength(data), 'X-Magic-Mirror-Bridge': '1' };
    if (session) headers['Mcp-Session-Id'] = session;
    const req = http.request(ADDRESS, { method: 'POST', headers, timeout: timeoutMs }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => {
        const text = Buffer.concat(chunks).toString('utf8');
        let body = null;
        if (text.trim()) {
          try {
            // A plain JSON answer, or the last "data:" line of an event stream.
            const json = /^\s*[{[]/.test(text) ? text : text.split(/\r?\n/).filter((l) => l.startsWith('data:')).map((l) => l.slice(5)).pop();
            body = json ? JSON.parse(json) : null;
          } catch (e) { return reject(new Error('The app sent an answer that is not JSON')); }
        }
        resolve({ status: res.statusCode, session: res.headers['mcp-session-id'] || null, body });
      });
      res.on('error', reject);
    });
    req.on('timeout', () => req.destroy(new Error('timed out')));
    req.on('error', reject);
    req.end(data);
  });
}

/** Say hello to the app so it knows which Claude app this is. Throws when it can't be reached. */
async function hello() {
  session = null;
  const r = await post({ jsonrpc: '2.0', id: 'hello-' + nextId++, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo } }, QUICK_TIMEOUT_MS);
  if (r.status !== 200 || !r.body || r.body.error) throw new Error('The app refused the connection');
  session = r.session;
  await post({ jsonrpc: '2.0', method: 'notifications/initialized' }, QUICK_TIMEOUT_MS).catch(() => {});
}

/** Pass a request on to the app; returns its JSON-RPC answer, or null when the app can't be reached. */
async function forward(method, params, timeoutMs) {
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      if (session === null) await hello();
    } catch (e) { return null; }                 // not open (nothing was sent that could have changed anything)
    let r;
    try {
      r = await post({ jsonrpc: '2.0', id: 'c-' + nextId++, method, params }, timeoutMs);
    } catch (e) {
      // The app went away or the call ran out of time. The call may or may not have been
      // applied, so it is not sent again.
      session = null;
      return { lost: String(e.message || e) };
    }
    // The app was restarted and no longer knows this session: nothing was applied, say hello again.
    if ((r.status === 404 || r.status === 400) && attempt === 0) { session = null; continue; }
    return r.body;
  }
  return null;
}

async function handle(msg) {
  const { id, method, params } = msg;
  const wantsAnswer = id !== undefined && id !== null;
  if (!wantsAnswer) return;                       // a notification: nothing to say
  switch (method) {
    case 'initialize': {
      if (params && params.clientInfo && params.clientInfo.name) clientInfo = params.clientInfo;
      const asked = params && params.protocolVersion;
      return result(id, {
        protocolVersion: VERSIONS.includes(asked) ? asked : VERSIONS[0],
        capabilities: { tools: { listChanged: false } },
        serverInfo: { name: 'magic-mirror', title: 'Magic Mirror', version: snapshot.version },
        instructions: snapshot.instructions,
      });
    }
    case 'ping': return result(id, {});
    case 'tools/list': {
      // The running app's own list when it is open (it may be newer than this connector's copy).
      const live = await forward('tools/list', params || {}, QUICK_TIMEOUT_MS);
      if (live && live.result && Array.isArray(live.result.tools)) return result(id, live.result);
      return result(id, { tools: snapshot.tools });
    }
    case 'tools/call': {
      const a = await forward('tools/call', params || {}, CALL_TIMEOUT_MS);
      if (a === null) return result(id, { content: [{ type: 'text', text: NOT_OPEN }], isError: true });
      if (a.lost) return result(id, { content: [{ type: 'text', text: 'Lost touch with Magic Mirror during this call (' + a.lost + '). It may or may not have been applied: look at the scene (get_scene) before trying again.' }], isError: true });
      if (a.error) return send({ jsonrpc: '2.0', id, error: a.error });
      return result(id, a.result);
    }
    case 'resources/list': return result(id, { resources: [] });
    case 'prompts/list': return result(id, { prompts: [] });
    default: return error(id, -32601, 'Method not found: ' + method);
  }
}

// One message per line in, one per line out. Answers go out in the order the calls came in.
let queue = Promise.resolve();
const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on('line', (line) => {
  if (!line.trim()) return;
  let msg;
  try { msg = JSON.parse(line); } catch (e) { return error(null, -32700, 'Parse error'); }
  if (Array.isArray(msg)) return error(null, -32600, 'Batches are not supported');
  queue = queue.then(() => handle(msg)).catch((e) => { log('error:', e && e.stack || e); if (msg.id !== undefined && msg.id !== null) error(msg.id, -32603, 'Internal error'); });
});
rl.on('close', () => queue.then(() => process.exit(0)));
log('ready; passing tool calls to', ADDRESS);
