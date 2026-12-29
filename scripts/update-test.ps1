# Installs an older release, lets it find the newest one by itself, quits it, and checks what is installed then.
param([string]$From = 'v0.3.0')
$ErrorActionPreference = 'Stop'
$setup = Join-Path $env:RUNNER_TEMP 'OpenDive-Setup.exe'
Invoke-WebRequest "https://github.com/jayden-ff/OpenDive/releases/download/$From/OpenDive-Setup.exe" -OutFile $setup
$latest = (Invoke-RestMethod 'https://api.github.com/repos/jayden-ff/OpenDive/releases/latest').tag_name
"From $From to $latest"
$app = Join-Path $env:LOCALAPPDATA 'Programs\OpenDive\opendive.exe'
Start-Process $setup
foreach ($i in 1..60) { Start-Sleep 1; if ((Test-Path $app) -and (Get-Process opendive -ErrorAction Ignore)) { break } }
"Installed: $(& $app --version)"
if ("v" + (& $app --version).Split(' ')[1] -ne $From) { throw 'The older version was not installed' }
$size = (Invoke-RestMethod 'https://api.github.com/repos/jayden-ff/OpenDive/releases/latest').assets.Where({ $_.name -eq 'OpenDive-Setup.exe' })[0].size
$file = $null
foreach ($i in 1..120) {
    $file = Get-ChildItem $env:LOCALAPPDATA, $env:APPDATA, $env:TEMP -Recurse -Filter *.download -ErrorAction Ignore | Where-Object Length -eq $size | Select-Object -First 1
    if ($file) { break }
    Start-Sleep 2
}
if (-not $file) { throw 'The update was not downloaded' }
"Downloaded after start: $($file.FullName)"
Start-Sleep 3
# The same as closing the window.
Get-Process opendive | ForEach-Object { "Close $($_.Id): $($_.CloseMainWindow())" }
foreach ($i in 1..30) { Start-Sleep 1; if (-not (Get-Process opendive -ErrorAction Ignore)) { break } }
$now = "v" + (& $app --version).Split(' ')[1]
"Installed now: $now"
if ($now -ne $latest) { throw "Expected $latest" }
'UPDATE PASS'
