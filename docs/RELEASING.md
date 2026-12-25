# Release Checklist

`.github/workflows/release.yml` builds and publishes the release when a `v*` tag is pushed (or when the workflow is run manually with a tag input).

1. Bump `version` in `Cargo.toml` and the `rewind` package version in `Cargo.lock`.
2. Update `RELEASE_NOTES.md`, `docs/index.html` (version and installer size in the `.facts` line, and JSON-LD `softwareVersion`), and `<lastmod>` in `docs/sitemap.xml`.
3. Re-run `tools/measure/env.ps1` and `tools/measure/sample.ps1` if the capture path changed; update both `README.md` and `docs/index.html` with identical measured values.
4. Build and verify locally:
   - `cargo check --workspace --all-targets --locked` with `RUSTFLAGS=-Dwarnings`
   - `cargo clippy --workspace --all-targets --locked -- -D warnings -A clippy::too_many_arguments -A clippy::type_complexity -A clippy::manual_range_patterns`
   - `cargo test --workspace --locked`
   - `cargo build --release --locked --bin rewind --bin rewind-daemon --bin rewind-snip`, then copy those three executables into `dist/` **before** building `Rewind-Setup` (its `build.rs` embeds the compressed `dist/` binaries).
   - `cargo build --release --locked --bin Rewind-Setup`, copy `target/release/Rewind-Setup.exe` to `dist/Rewind-Setup-x64.exe` and `dist/Rewind-Setup.exe`, and regenerate `dist/Rewind-Setup-x64.exe.sha256` / `.md5`. Record the exact installer byte size and update the size shown on `docs/index.html`.
5. Commit the intended version, docs, workflow, and source changes to `main` and push: `git push origin main`.
6. Tag and push the tag, which triggers the release workflow:

   ```powershell
   git tag v2.0.0
   git push origin v2.0.0
   ```

7. Watch **Actions → Build & Publish Release**. It rebuilds `rewind`, `rewind-daemon`, and `rewind-snip`, packages `dist/Rewind-Setup-x64.exe`, publishes the GitHub Release using `RELEASE_NOTES.md`, attaches the installer plus `.sha256` / `.md5`, and notifies Discord if the webhook secret is set.
8. Verify `https://github.com/BioBuch/Rewind/releases/latest/download/Rewind-Setup-x64.exe` resolves, checksums match the release assets, and GitHub Pages shows the new version.

Note: binaries are unsigned (SmartScreen prompts are expected), and the daemon runs at normal user integrity without UAC.
