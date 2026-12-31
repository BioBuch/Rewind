param(
    [Parameter(Mandatory = $true)]
    [string]$Version,

    [Parameter(Mandatory = $true)]
    [string]$Sha256,

    [string]$OutDir = "dist/winget"
)

$ErrorActionPreference = "Stop"
$cleanVer = $Version.TrimStart('v')
$shaUpper = $Sha256.Trim().ToUpperInvariant()
if ($shaUpper -notmatch '^[0-9A-F]{64}$') {
    throw "Sha256 must be a 64-character hex string."
}

$targetDir = Join-Path $OutDir $cleanVer
New-Item -ItemType Directory -Force -Path $targetDir | Out-Null

$versionYaml = @"
# Created with Rewind WinGet manifest generator
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.version.1.6.0.schema.json

PackageIdentifier: BioBuch.Rewind
PackageVersion: $cleanVer
DefaultLocale: en-US
ManifestType: version
ManifestVersion: 1.6.0
"@

$localeYaml = @"
# Created with Rewind WinGet manifest generator
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.defaultLocale.1.6.0.schema.json

PackageIdentifier: BioBuch.Rewind
PackageVersion: $cleanVer
PackageLocale: en-US
Publisher: BioBuch
PublisherUrl: https://github.com/BioBuch
PublisherSupportUrl: https://github.com/BioBuch/Rewind/issues
PackageName: Rewind
PackageUrl: https://github.com/BioBuch/Rewind
License: GPL-3.0-only
LicenseUrl: https://github.com/BioBuch/Rewind/blob/main/LICENSE
ShortDescription: Lightweight Windows 11 native instant-replay game clipper and screen recorder.
Tags:
- clip
- clipper
- gaming
- instant-replay
- recorder
- replay
- screen-recorder
- video
ReleaseNotesUrl: https://github.com/BioBuch/Rewind/releases/tag/v$cleanVer
ManifestType: defaultLocale
ManifestVersion: 1.6.0
"@

$installerYaml = @"
# Created with Rewind WinGet manifest generator
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.installer.1.6.0.schema.json

PackageIdentifier: BioBuch.Rewind
PackageVersion: $cleanVer
Platform:
- Windows.Desktop
MinimumOSVersion: 10.0.22000.0
InstallerType: exe
Scope: user
InstallModes:
- interactive
- silent
InstallerSwitches:
  Silent: --silent
  SilentWithProgress: --silent
UpgradeBehavior: install
AppsAndFeaturesEntries:
- DisplayName: Rewind
  Publisher: BioBuch
  DisplayVersion: $cleanVer
Installers:
- Architecture: x64
  InstallerUrl: https://github.com/BioBuch/Rewind/releases/download/v$cleanVer/Rewind-Setup-x64.exe
  InstallerSha256: $shaUpper
ManifestType: installer
ManifestVersion: 1.6.0
"@

$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[IO.File]::WriteAllText((Join-Path $targetDir "BioBuch.Rewind.yaml"), $versionYaml.Replace("`r`n", "`n"), $utf8NoBom)
[IO.File]::WriteAllText((Join-Path $targetDir "BioBuch.Rewind.locale.en-US.yaml"), $localeYaml.Replace("`r`n", "`n"), $utf8NoBom)
[IO.File]::WriteAllText((Join-Path $targetDir "BioBuch.Rewind.installer.yaml"), $installerYaml.Replace("`r`n", "`n"), $utf8NoBom)

Write-Host "Generated WinGet manifests in $targetDir"
