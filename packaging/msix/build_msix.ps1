param(
    [switch]$SkipBuild,
    [switch]$TestSign,
    [string]$OutPath = ""
)

$ErrorActionPreference = "Stop"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$manifestPath = Join-Path $PSScriptRoot "AppxManifest.xml"
$assetsDir = Join-Path $PSScriptRoot "Assets"
$sourceIcon = Join-Path $repoRoot "assets\icon_blue.png"

[xml]$manifest = Get-Content $manifestPath
$version = $manifest.Package.Identity.Version
$publisher = $manifest.Package.Identity.Publisher

if ([string]::IsNullOrWhiteSpace($OutPath)) {
    $distDir = Join-Path $repoRoot "dist"
    New-Item -ItemType Directory -Force -Path $distDir | Out-Null
    $OutPath = Join-Path $distDir "Rewind-$version-x64.msix"
}

function Find-SdkTool([string]$name) {
    $found = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter $name -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match '\\x64\\' } |
        Sort-Object FullName -Descending |
        Select-Object -First 1
    if (-not $found) { throw "Windows SDK tool not found: $name" }
    return $found.FullName
}

$makeAppx = Find-SdkTool "makeappx.exe"
$makePri = Find-SdkTool "makepri.exe"
$signTool = Find-SdkTool "signtool.exe"

Add-Type -AssemblyName System.Drawing

function Save-ResizedPng([System.Drawing.Image]$src, [int]$w, [int]$h, [string]$dest) {
    $bmp = New-Object System.Drawing.Bitmap($w, $h, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    try {
        $g.Clear([System.Drawing.Color]::Transparent)
        $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
        $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
        $g.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
        $side = [Math]::Min($w, $h)
        if ($w -ne $h) {
            $side = [int][Math]::Round($h * 0.72)
        }
        $x = [int][Math]::Floor(($w - $side) / 2.0)
        $y = [int][Math]::Floor(($h - $side) / 2.0)
        $g.DrawImage($src, $x, $y, $side, $side)
        $bmp.Save($dest, [System.Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $g.Dispose()
        $bmp.Dispose()
    }
}

New-Item -ItemType Directory -Force -Path $assetsDir | Out-Null
$srcImg = [System.Drawing.Image]::FromFile($sourceIcon)
try {
    $specs = @(
        @{ Name = "Square44x44Logo.png"; W = 44; H = 44 },
        @{ Name = "Square44x44Logo.scale-100.png"; W = 44; H = 44 },
        @{ Name = "Square44x44Logo.scale-200.png"; W = 88; H = 88 },
        @{ Name = "Square44x44Logo.scale-400.png"; W = 176; H = 176 },
        @{ Name = "Square150x150Logo.png"; W = 150; H = 150 },
        @{ Name = "Square150x150Logo.scale-100.png"; W = 150; H = 150 },
        @{ Name = "Square150x150Logo.scale-200.png"; W = 300; H = 300 },
        @{ Name = "Square150x150Logo.scale-400.png"; W = 600; H = 600 },
        @{ Name = "StoreLogo.png"; W = 50; H = 50 },
        @{ Name = "StoreLogo.scale-100.png"; W = 50; H = 50 },
        @{ Name = "StoreLogo.scale-200.png"; W = 100; H = 100 },
        @{ Name = "StoreLogo.scale-400.png"; W = 200; H = 200 },
        @{ Name = "Wide310x150Logo.png"; W = 310; H = 150 },
        @{ Name = "Wide310x150Logo.scale-100.png"; W = 310; H = 150 },
        @{ Name = "Wide310x150Logo.scale-200.png"; W = 620; H = 300 },
        @{ Name = "Wide310x150Logo.scale-400.png"; W = 1240; H = 600 }
    )
    foreach ($t in @(16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 80, 96, 256)) {
        $specs += @{ Name = "Square44x44Logo.targetsize-$t.png"; W = $t; H = $t }
        $specs += @{ Name = "Square44x44Logo.targetsize-${t}_altform-unplated.png"; W = $t; H = $t }
    }
    foreach ($s in $specs) {
        Save-ResizedPng $srcImg $s.W $s.H (Join-Path $assetsDir $s.Name)
    }
} finally {
    $srcImg.Dispose()
}

if (-not $SkipBuild) {
    Push-Location $repoRoot
    try {
        cargo build --release --locked --bin rewind --bin rewind-daemon --bin rewind-snip
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    } finally {
        Pop-Location
    }
}

$sherpaExpected = @{
    "sherpa-onnx-c-api.dll" = "4f56a664894d71f225ec9605eb02dea65cc9d6475004bb88da053e8787831e1e"
    "onnxruntime.dll"       = "6d1f09122e4337740564c01dcb342491e768c27c9bd19d32bc56f41d0d9671c8"
}
$sherpaUrl = "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/sherpa-onnx-v2.0.3-win-x64-shared-MT-MinSizeRel-no-tts-lib.tar.bz2"
$sherpaArchiveSha = "9cc076103d8d9fbf2d6b50c1fbb084080efc076fc6a2cf45f54c5a02e9eab9a2"
$localSherpaDirs = @(
    (Join-Path $env:APPDATA "Rewind\kws\sherpa-onnx-v2.0.3-win-x64-shared-MT-MinSizeRel-no-tts\lib"),
    (Join-Path $env:APPDATA "Rewind\kws\sherpa-onnx-v2.0.3-win-x64-shared-MT-MinSizeRel-no-tts\bin"),
    (Join-Path $env:APPDATA "Rewind\kws\sherpa-onnx-v2.0.3-win-x64-shared-MT-MinSizeRel-no-tts")
)

$stageDir = Join-Path $repoRoot "target\msix_stage"
if (Test-Path $stageDir) { Remove-Item -Recurse -Force $stageDir }
New-Item -ItemType Directory -Force -Path $stageDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $stageDir "Assets") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $stageDir "sherpa-onnx") | Out-Null

Copy-Item -Force $manifestPath (Join-Path $stageDir "AppxManifest.xml")
Copy-Item -Force (Join-Path $assetsDir "*.png") (Join-Path $stageDir "Assets")
foreach ($bin in @("rewind.exe", "rewind-daemon.exe", "rewind-snip.exe")) {
    $srcBin = Join-Path $repoRoot "target\release\$bin"
    if (-not (Test-Path $srcBin)) { throw "Missing release binary: $srcBin" }
    Copy-Item -Force $srcBin (Join-Path $stageDir $bin)
}
$repoLicense = Join-Path $repoRoot "LICENSE"
if (Test-Path $repoLicense) {
    Copy-Item -Force $repoLicense (Join-Path $stageDir "LICENSE")
}
Copy-Item -Force (Join-Path $PSScriptRoot "THIRD_PARTY_NOTICES.txt") (Join-Path $stageDir "sherpa-onnx\THIRD_PARTY_NOTICES.txt")

$needDownload = $false
foreach ($dll in $sherpaExpected.Keys) {
    $matched = $null
    foreach ($dir in $localSherpaDirs) {
        $candidate = Join-Path $dir $dll
        if ((Test-Path $candidate) -and ((Get-FileHash $candidate -Algorithm SHA256).Hash.ToLower() -eq $sherpaExpected[$dll])) {
            $matched = $candidate
            break
        }
    }
    if ($matched) {
        Copy-Item -Force $matched (Join-Path $stageDir "sherpa-onnx\$dll")
    } else {
        $needDownload = $true
    }
}

if ($needDownload) {
    $tmpDir = Join-Path $repoRoot "target\msix_sherpa_tmp"
    if (Test-Path $tmpDir) { Remove-Item -Recurse -Force $tmpDir }
    New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null
    $archive = Join-Path $tmpDir "sherpa.tar.bz2"
    Invoke-WebRequest -Uri $sherpaUrl -OutFile $archive
    $gotSha = (Get-FileHash $archive -Algorithm SHA256).Hash.ToLower()
    if ($gotSha -ne $sherpaArchiveSha) {
        throw "sherpa-onnx archive SHA-256 mismatch: expected $sherpaArchiveSha, got $gotSha"
    }
    tar -xjf $archive -C $tmpDir
    if ($LASTEXITCODE -ne 0) { throw "tar extract failed" }
    foreach ($dll in $sherpaExpected.Keys) {
        $found = Get-ChildItem $tmpDir -Recurse -Filter $dll | Select-Object -First 1
        if (-not $found) { throw "Missing $dll in sherpa-onnx archive" }
        $dllSha = (Get-FileHash $found.FullName -Algorithm SHA256).Hash.ToLower()
        if ($dllSha -ne $sherpaExpected[$dll]) {
            throw "$dll SHA-256 mismatch: expected $($sherpaExpected[$dll]), got $dllSha"
        }
        Copy-Item -Force $found.FullName (Join-Path $stageDir "sherpa-onnx\$dll")
    }
    Remove-Item -Recurse -Force $tmpDir
}

$priConfig = Join-Path $repoRoot "target\msix_priconfig.xml"
& $makePri createconfig /cf $priConfig /dq en-US /o
if ($LASTEXITCODE -ne 0) { throw "makepri createconfig failed" }
[xml]$priXml = Get-Content $priConfig
$packagingNode = $priXml.resources.packaging
if ($packagingNode) {
    [void]$priXml.resources.RemoveChild($packagingNode)
    $priXml.Save($priConfig)
}
& $makePri new /pr $stageDir /cf $priConfig /mn (Join-Path $stageDir "AppxManifest.xml") /of (Join-Path $stageDir "resources.pri") /o
if ($LASTEXITCODE -ne 0) { throw "makepri new failed" }

& $makeAppx pack /d $stageDir /p $OutPath /o
if ($LASTEXITCODE -ne 0) { throw "makeappx pack failed" }

if ($TestSign) {
    $cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq $publisher -and $_.HasPrivateKey } | Select-Object -First 1
    if (-not $cert) {
        $cert = New-SelfSignedCertificate -Type Custom -Subject $publisher -KeyUsage DigitalSignature -FriendlyName "Rewind MSIX Test Cert" -CertStoreLocation "Cert:\CurrentUser\My" -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")
    }
    & $signTool sign /fd SHA256 /sha1 $cert.Thumbprint $OutPath
    if ($LASTEXITCODE -ne 0) { throw "signtool failed" }
}

Write-Output "MSIX ready: $OutPath ($([Math]::Round((Get-Item $OutPath).Length / 1MB, 2)) MB)"
