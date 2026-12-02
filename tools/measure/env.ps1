$cpu  = (Get-CimInstance Win32_Processor).Name
$gpu  = (Get-CimInstance Win32_VideoController).Name -join ' / '
$os   = (Get-CimInstance Win32_OperatingSystem)
$disp = Get-CimInstance Win32_VideoController | Select-Object CurrentHorizontalResolution, CurrentVerticalResolution, CurrentRefreshRate
"CPU: $cpu"
"GPU: $gpu"
"OS:  $($os.Caption) build $($os.BuildNumber)"
"RAM: $([math]::Round($os.TotalVisibleMemorySize/1MB,1)) GB"
foreach ($d in $disp) { "Display: $($d.CurrentHorizontalResolution)x$($d.CurrentVerticalResolution) @ $($d.CurrentRefreshRate) Hz" }
