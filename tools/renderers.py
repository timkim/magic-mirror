"""Which renderer the scoring tools run: the native one (rust/target/release/prism) or the
headless TypeScript one (.build/render.mjs, kept as a cross-check until the web app goes).

Both take the same arguments: <scene.vox> <out.png> --samples N --set key=value ...
"""
import os, shutil, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RUST = os.path.join(ROOT, 'rust')
PRISM = os.path.join(RUST, 'target', 'release', 'prism.exe' if os.name == 'nt' else 'prism')
NODE_RENDER = os.path.join(ROOT, '.build', 'render.mjs')
BUILD_HINT = 'build it with `cargo build --release` in rust/ (Rust from https://rustup.rs)'


def _newest_source():
    """The latest change to anything the prism binary is built from."""
    newest = 0.0
    for top in ('src', 'shaders', 'build.rs', 'Cargo.toml', 'Cargo.lock', os.path.join('..', 'src', 'render', 'shaders')):
        path = os.path.join(RUST, top)
        if os.path.isfile(path):
            newest = max(newest, os.path.getmtime(path))
        for folder, _, files in os.walk(path):
            for f in files:
                newest = max(newest, os.path.getmtime(os.path.join(folder, f)))
    return newest


def _build_prism():
    for extra in (['--offline'], []):  # offline first: no waiting on the network when everything is cached
        if subprocess.run(['cargo', 'build', '--release'] + extra, cwd=RUST).returncode == 0:
            return True
    return False


def command(renderer, build=True):
    """The start of the render command line for 'rust' or 'node'. Exits with what to do when
    the renderer isn't there. The Rust one is built first when it is missing or older than its
    sources (and cargo is installed); pass build=False to use whatever binary exists."""
    if renderer == 'node':
        if not os.path.exists(NODE_RENDER):
            sys.exit('.build/render.mjs is missing: use `npm run match`, or run `npm run render` once (needs Node)')
        return ['node', NODE_RENDER]
    missing = not os.path.exists(PRISM)
    stale = not missing and os.path.getmtime(PRISM) < _newest_source()
    if (missing or stale) and build:
        if shutil.which('cargo'):
            print(f"rust/target/release/prism is {'missing' if missing else 'older than its sources'}: building it (cargo build --release)...", file=sys.stderr, flush=True)
            if not _build_prism():
                sys.exit('building prism failed; see the errors above')
        elif missing:
            sys.exit(f'rust/target/release/prism is missing and cargo is not installed: {BUILD_HINT}')
    if not os.path.exists(PRISM):
        sys.exit(f'rust/target/release/prism is missing: {BUILD_HINT}')
    if stale and not build:
        print('note: rust/target/release/prism is older than its sources (--no-build)', file=sys.stderr)
    return [PRISM, 'render']
