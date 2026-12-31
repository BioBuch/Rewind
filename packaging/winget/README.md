# WinGet Packaging (`BioBuch.Rewind`)

## 1. First-time submission to `microsoft/winget-pkgs`

After publishing a GitHub Release (e.g. `v2.1.0`), grab the SHA-256 from `Rewind-Setup-x64.exe.sha256` and generate the manifests:

```powershell
.\packaging\winget\generate_winget_manifests.ps1 -Version 2.1.0 -Sha256 <SHA256>
winget validate --manifest dist\winget\2.1.0
```

Submit the folder to `microsoft/winget-pkgs` using `wingetcreate`:

```powershell
winget install Microsoft.WingetCreate
wingetcreate submit dist\winget\2.1.0
```

Once Microsoft's automated validation merges the PR, anyone can install Rewind with:

```powershell
winget install BioBuch.Rewind
```

## 2. Automatic updates on future releases

After the first manifest is accepted, add a GitHub Personal Access Token (`public_repo` scope) as repository secret `WINGET_TOKEN`. The `Build & Publish Release` workflow will automatically open a WinGet update PR on every new `v*` tag.
