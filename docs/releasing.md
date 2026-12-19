# Releasing a version

Every change to the app follows these steps, so the app, the changelog and the Claude connector stay in step.

1. **Version:** bump `version` in `rust/app/Cargo.toml` and the matching `magic-mirror` entry in `rust/Cargo.lock`. If the renderer changed (anything the farm fingerprint covers, see `rust/build.rs`), bump `rust/Cargo.toml` and its lock entry too; every farm PC then needs the new build.
2. **Changelog:** add a `## <version>` section at the top of `CHANGELOG.md`.
3. **Checks:** in `rust/`, `cargo test -p magic-mirror` and `cargo test -p magic-prism`. If the renderer changed, also `python3 tools/match-score.py --check test-scenes/reference/baseline-scores.json` from the repository root.
4. **Connector:** `python3 connector/pack.py`, then `node connector/test.js`. This refreshes `connector/manifest.json` and `connector/server/tools.json` (commit them) and writes `connector/dist/magic-mirror.mcpb`.
5. **Publish the connector:** copy `connector/dist/magic-mirror.mcpb` to `magic-mirror/magic-mirror.mcpb` in [ai-magicavoxel-creative-toolkit](https://github.com/timkim/ai-magicavoxel-creative-toolkit), update the version its README names, and push. That file is what the README's download link serves.
6. **Push** to `main`. CI builds and tests on Linux and Windows.
7. **Installer (when wanted):** tag the commit `v<version>` and push the tag. The Release workflow builds the installer and publishes it; installed copies then offer the update.

[Back to the README](../README.md)
