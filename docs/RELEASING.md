# Release Checklist

1. Bump `version` in `Cargo.toml`.
2. Update `RELEASE_NOTES.md`, `docs/index.html` `#version-badge`, and JSON-LD `softwareVersion` to match `Cargo.toml`.
3. Update `<lastmod>` in `docs/sitemap.xml`.
4. Re-run `tools/measure/env.ps1` and `tools/measure/sample.ps1` if the capture path changed; update both `README.md` and `docs/index.html` with identical measured values.
5. Build release binaries (`cargo build --release --bin rewind --bin rewind-daemon` and `Rewind-Setup-x64.exe`), record exact byte sizes, and attach installer plus SHA-256 checksums to the GitHub Release (note that binaries are unsigned and SmartScreen prompts are expected).
6. Tag, publish, verify the download link resolves (`releases/latest/download/Rewind-Setup-x64.exe`), and confirm the GitHub Pages site shows the new version.
