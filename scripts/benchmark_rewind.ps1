param(
    [string]$ProcessName = "FortniteClient-Win64-Shipping",
    [int]$SecondsPerRun = 20,
    [int]$WarmupSeconds = 3,
    [string]$DaemonExe = ""
)

$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
if (-not $DaemonExe) {
    $cand1 = Join-Path $RepoRoot "target\release\rewind-daemon.exe"
    $cand2 = Join-Path $env:LOCALAPPDATA "Programs\Rewind\rewind-daemon.exe"
    if (Test-Path $cand1) { $DaemonExe = $cand1 }
    elseif (Test-Path $cand2) { $DaemonExe = $cand2 }
    else { throw "Could not find rewind-daemon.exe. Pass -DaemonExe <path>." }
}

$WorkDir = Join-Path $RepoRoot "target\benchmark"
New-Item -ItemType Directory -Force -Path $WorkDir | Out-Null
$PresentMon = Join-Path $WorkDir "PresentMon.exe"

if (-not (Test-Path $PresentMon)) {
    Write-Host "Downloading Intel PresentMon CLI..."
    $rel = Invoke-RestMethod "https://api.github.com/repos/GameTechDev/PresentMon/releases/latest" -Headers @{ "User-Agent" = "RewindBench" }
    $asset = $rel.assets | Where-Object { $_.name -match '^PresentMon-.*-x64\.exe$' } | Select-Object -First 1
    if (-not $asset) { throw "Could not locate PresentMon x64 release asset." }
    Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $PresentMon -UseBasicParsing
}

function Get-Percentile([double[]]$Sorted, [double]$P) {
    if ($Sorted.Count -eq 0) { return 0.0 }
    $idx = [Math]::Min($Sorted.Count - 1, [Math]::Max(0, [int][Math]::Ceiling(($P / 100.0) * $Sorted.Count) - 1))
    return $Sorted[$idx]
}

function Parse-PresentMonCsv([string]$CsvPath) {
    $rows = Import-Csv $CsvPath
    if (-not $rows -or $rows.Count -eq 0) {
        throw "No frames captured in $CsvPath (is $ProcessName running and are you running as Administrator?)"
    }
    $ftList = New-Object System.Collections.Generic.List[double]
    $latList = New-Object System.Collections.Generic.List[double]
    foreach ($r in $rows) {
        $ft = 0.0
        if ([double]::TryParse($r.MsBetweenPresents, [System.Globalization.NumberStyles]::Float, [System.Globalization.CultureInfo]::InvariantCulture, [ref]$ft) -and $ft -gt 0.0) {
            $ftList.Add($ft)
        }
        $latVal = 0.0
        $latStr = if ($r.PSObject.Properties.Name -contains 'MsUntilDisplayed') { $r.MsUntilDisplayed } elseif ($r.PSObject.Properties.Name -contains 'MsBetweenDisplayChange') { $r.MsBetweenDisplayChange } else { $null }
        if ($latStr -and [double]::TryParse($latStr, [System.Globalization.NumberStyles]::Float, [System.Globalization.CultureInfo]::InvariantCulture, [ref]$latVal) -and $latVal -gt 0.0) {
            $latList.Add($latVal)
        }
    }
    if ($ftList.Count -eq 0) { throw "No valid MsBetweenPresents samples in $CsvPath" }
    $sorted = $ftList.ToArray()
    [Array]::Sort($sorted)
    $meanFt = ($sorted | Measure-Object -Average).Average
    $minFt = $sorted[0]
    $p99Ft = Get-Percentile $sorted 99.0
    $p999Ft = Get-Percentile $sorted 99.9
    $avgLat = if ($latList.Count -gt 0) { ($latList.ToArray() | Measure-Object -Average).Average } else { $meanFt }
    return [PSCustomObject]@{
        Frames    = $sorted.Count
        AvgFps    = [Math]::Round(1000.0 / $meanFt, 1)
        MaxFps    = [Math]::Round(1000.0 / $minFt, 1)
        Low1Fps   = [Math]::Round(1000.0 / $p99Ft, 1)
        Low01Fps  = [Math]::Round(1000.0 / $p999Ft, 1)
        LatencyMs = [Math]::Round($avgLat, 2)
    }
}

$targetProc = Get-Process -Name $ProcessName -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $targetProc) {
    throw "Process '$ProcessName' is not running. Launch Fortnite Creative first, then re-run."
}

$AppDir = Join-Path $env:LOCALAPPDATA "Rewind"
$CfgPath = Join-Path $AppDir "config.toml"
$BackupCfg = if (Test-Path $CfgPath) { Get-Content $CfgPath -Raw } else { $null }

function Set-RewindMode([string]$Res, [string]$Fps) {
    Get-Process rewind,rewind-daemon -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 300
    New-Item -ItemType Directory -Force -Path $AppDir | Out-Null
    if (-not (Test-Path $CfgPath)) {
        Set-Content -Path $CfgPath -Value "resolution = `"$Res`"`nfps = `"$Fps`"`nreplay_on = true`n" -Encoding UTF8
    } else {
        $raw = Get-Content $CfgPath -Raw
        $raw = if ($raw -match '(?m)^resolution\s*=') { [regex]::Replace($raw, '(?m)^resolution\s*=.*$', "resolution = `"$Res`"") } else { "resolution = `"$Res`"`n$raw" }
        $raw = if ($raw -match '(?m)^fps\s*=') { [regex]::Replace($raw, '(?m)^fps\s*=.*$', "fps = `"$Fps`"") } else { "fps = `"$Fps`"`n$raw" }
        $raw = if ($raw -match '(?m)^replay_on\s*=') { [regex]::Replace($raw, '(?m)^replay_on\s*=.*$', "replay_on = true") } else { "replay_on = true`n$raw" }
        Set-Content -Path $CfgPath -Value $raw -Encoding UTF8
    }
    Start-Process $DaemonExe
}

$modes = @(
    @{ Name = "Baseline (No Rewind)"; Res = $null; Fps = $null },
    @{ Name = "Rewind 1080p 60fps";  Res = "P1080"; Fps = "Fps60" },
    @{ Name = "Rewind 1080p 120fps"; Res = "P1080"; Fps = "Fps120" },
    @{ Name = "Rewind 1440p 60fps";  Res = "P1440"; Fps = "Fps60" },
    @{ Name = "Rewind 4K 60fps";     Res = "K4";    Fps = "Fps60" }
)

$results = @()
try {
    foreach ($m in $modes) {
        Write-Host "`n=== Running: $($m.Name) ===" -ForegroundColor Cyan
        if ($null -eq $m.Res) {
            Get-Process rewind,rewind-daemon -ErrorAction SilentlyContinue | Stop-Process -Force
        } else {
            Set-RewindMode $m.Res $m.Fps
        }
        Write-Host "Warming up ${WarmupSeconds}s..."
        Start-Sleep -Seconds $WarmupSeconds

        $csv = Join-Path $WorkDir ("{0}.csv" -f ($m.Name -replace '[^A-Za-z0-9]+','_'))
        Remove-Item $csv -ErrorAction SilentlyContinue
        Write-Host "Capturing PresentMon for ${SecondsPerRun}s..."
        & $PresentMon --process_name "$ProcessName.exe" --timed $SecondsPerRun --terminate_after_timed --output_file $csv --stop_existing_session --no_console_stats | Out-Null

        $stats = Parse-PresentMonCsv $csv
        $dProc = Get-Process rewind-daemon -ErrorAction SilentlyContinue | Select-Object -First 1
        $ramMb = if ($dProc) { [Math]::Round($dProc.WorkingSet64 / 1MB, 1) } else { 0.0 }
        $results += [PSCustomObject]@{
            Mode      = $m.Name
            AvgFps    = $stats.AvgFps
            MaxFps    = $stats.MaxFps
            Low1Fps   = $stats.Low1Fps
            Low01Fps  = $stats.Low01Fps
            LatencyMs = $stats.LatencyMs
            DaemonMB  = $ramMb
            Frames    = $stats.Frames
        }
    }
}
finally {
    Get-Process rewind,rewind-daemon -ErrorAction SilentlyContinue | Stop-Process -Force
    if ($null -ne $BackupCfg) {
        Set-Content -Path $CfgPath -Value $BackupCfg -Encoding UTF8
    } else {
        Remove-Item $CfgPath -ErrorAction SilentlyContinue
    }
    Start-Process $DaemonExe
}

Write-Host "`n| Mode | Avg FPS | Max FPS | 1% Low | 0.1% Low | Avg Latency (ms) | Daemon RAM (MB) | Frames |"
Write-Host "|---|---:|---:|---:|---:|---:|---:|---:|"
foreach ($r in $results) {
    Write-Host ("| {0} | {1} | {2} | {3} | {4} | {5} | {6} | {7} |" -f $r.Mode, $r.AvgFps, $r.MaxFps, $r.Low1Fps, $r.Low01Fps, $r.LatencyMs, $r.DaemonMB, $r.Frames)
}
