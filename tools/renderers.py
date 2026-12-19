"""The renderer the scoring tools run: rust/target/release/prism, built first when it is missing
or older than its sources.

It takes: <scene.vox> <out.png> --samples N --set key=value ...
"""
import os, shutil, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RUST = os.path.join(ROOT, 'rust')
PRISM = os.path.join(RUST, 'target', 'release', 'prism.exe' if os.name == 'nt' else 'prism')
BUILD_HINT = 'build it with `cargo build --release` in rust/ (Rust from https://rustup.rs)'


def _newest_source():
    """The latest change to anything the prism binary is built from."""
    newest = 0.0
    for top in ('src', 'shaders', 'build.rs', 'Cargo.toml', 'Cargo.lock'):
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


def command(build=True):
    """The start of the render command line. Exits with what to do when prism isn't there. It is
    built first when it is missing or older than its sources (and cargo is installed); pass
    build=False to use whatever binary exists."""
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
