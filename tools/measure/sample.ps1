param(
  [string]$Name = "rewind-daemon",
  [int]$ProcessId = 0,
  [int]$Seconds = 120,
  [int]$IntervalMs = 5000,
  [string]$Out = "tools/measure/samples.csv"
)
"ts,working_set_mb,private_mb,cpu_seconds,threads" | Set-Content $Out
$p = if ($ProcessId -gt 0) { Get-Process -Id $ProcessId -ErrorAction Stop } else { Get-Process $Name -ErrorAction Stop }
$end = (Get-Date).AddSeconds($Seconds)
while ((Get-Date) -lt $end) {
  $p.Refresh()
  $ws  = [math]::Round($p.WorkingSet64 / 1MB, 1)
  $priv= [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
  $cpu = [math]::Round($p.TotalProcessorTime.TotalSeconds, 2)
  "{0},{1},{2},{3},{4}" -f (Get-Date -Format o), $ws, $priv, $cpu, $p.Threads.Count | Add-Content $Out
  Start-Sleep -Milliseconds $IntervalMs
}
Import-Csv $Out | Measure-Object working_set_mb -Average -Maximum -Minimum | Format-List
Import-Csv $Out | Measure-Object private_mb -Average -Maximum -Minimum | Format-List
$rows = Import-Csv $Out
$span = ([datetime]$rows[-1].ts - [datetime]$rows[0].ts).TotalSeconds
$cpuDelta = [double]$rows[-1].cpu_seconds - [double]$rows[0].cpu_seconds
$cores = (Get-CimInstance Win32_ComputerSystem).NumberOfLogicalProcessors
if ($span -gt 0) {
  "avg_cpu_percent_of_one_core: {0}" -f [math]::Round(($cpuDelta / $span) * 100, 2)
  "avg_cpu_percent_of_machine:  {0}" -f [math]::Round(($cpuDelta / $span / $cores) * 100, 2)
}
