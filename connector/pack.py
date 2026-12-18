#!/usr/bin/env python3
"""Build connector/dist/magic-mirror.mcpb, the one-click Claude desktop install.

It asks a built magic-mirror for its tool list (so the package always matches the app), stamps
the app's version into the manifest and zips the connector.

    cargo build -p magic-mirror            (in rust/; a debug build is fine and is what this uses)
    python3 connector/pack.py [path/to/magic-mirror]
"""
import json, re, subprocess, sys, zipfile
from pathlib import Path

here = Path(__file__).resolve().parent
root = here.parent
version = re.search(r'^version = "([^"]+)"', (root / 'rust/app/Cargo.toml').read_text(), re.M).group(1)
exe = Path(sys.argv[1]) if len(sys.argv) > 1 else next((p for p in [root / 'rust/target/debug/magic-mirror', root / 'rust/target/debug/magic-mirror.exe'] if p.exists()), None)
if not exe or not exe.exists():
    sys.exit('Build the app first (cargo build -p magic-mirror in rust/), or give the path to a debug build of magic-mirror.')

# The app's own bridge answers these without the app window running.
asks = [{'jsonrpc': '2.0', 'id': 1, 'method': 'initialize', 'params': {'protocolVersion': '2025-06-18', 'capabilities': {}, 'clientInfo': {'name': 'pack', 'version': version}}},
        {'jsonrpc': '2.0', 'id': 2, 'method': 'tools/list'}]
out = subprocess.run([str(exe), '--claude-bridge'], input='\n'.join(json.dumps(a) for a in asks) + '\n', capture_output=True, text=True, timeout=60).stdout
answers = {a['id']: a for a in (json.loads(l) for l in out.splitlines() if l.strip())}
init, tools = answers[1]['result'], answers[2]['result']['tools']
assert init['serverInfo']['version'] == version, (init['serverInfo'], version)
snapshot = {'version': version, 'instructions': init['instructions'], 'tools': tools}
(here / 'server/tools.json').write_text(json.dumps(snapshot, indent=1) + '\n')

manifest = json.loads((here / 'manifest.json').read_text())
manifest['version'] = version
manifest['tools'] = [{'name': t['name'], 'description': t['description'].split('. ')[0].rstrip('.') + '.'} for t in tools]
(here / 'manifest.json').write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + '\n')

dist = here / 'dist'; dist.mkdir(exist_ok=True)
target = dist / 'magic-mirror.mcpb'
files = ['manifest.json', 'package.json', 'server/index.js', 'server/tools.json'] + (['icon.png'] if (here / 'icon.png').exists() else [])
with zipfile.ZipFile(target, 'w', zipfile.ZIP_DEFLATED) as z:
    for f in files:
        info = zipfile.ZipInfo(f, date_time=(2026, 1, 1, 0, 0, 0)); info.compress_type = zipfile.ZIP_DEFLATED; info.external_attr = 0o644 << 16
        z.writestr(info, (here / f).read_bytes())            # fixed dates: the same inputs give the same file
print(f'{target.relative_to(root)}: Magic Mirror {version}, {len(tools)} tools, {target.stat().st_size} bytes')
