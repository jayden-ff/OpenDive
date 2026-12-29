# Installs an older release, lets it find the newest one by itself, presses its update button, and checks what runs then.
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

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$ui = [System.Windows.Automation.AutomationElement]
function Find-Buttons {
    $kind = [System.Windows.Automation.PropertyCondition]::new($ui::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)
    foreach ($process in Get-Process opendive -ErrorAction Ignore) {
        $own = [System.Windows.Automation.PropertyCondition]::new($ui::ProcessIdProperty, $process.Id)
        foreach ($window in $ui::RootElement.FindAll('Children', $own)) { $window.FindAll('Descendants', $kind) }
    }
}
# From 0.4.0 on one button does it. Before that, "Update ready" leads to the page with the button. The others skip the introduction.
$wanted = 'Restart and update', 'Install and restart', 'Update ready', 'Skip', 'Not now', 'Skip setup', 'Continue', 'Get started', 'Next', 'Done', 'Finish'
$old = (Get-Process opendive).Id
$seen = ''
foreach ($i in 1..40) {
    Start-Sleep 2
    $new = Get-Process opendive -ErrorAction Ignore | Where-Object Id -notin $old
    if ($new) { "Restarted by itself as $($new.Id)"; break }
    $buttons = @(Find-Buttons)
    $names = ($buttons | ForEach-Object { $_.Current.Name }) -join ' | '
    if ($names -ne $seen) { "Buttons: $names"; $seen = $names }
    foreach ($name in $wanted) {
        $button = $buttons | Where-Object { $_.Current.Name -eq $name -and $_.Current.IsEnabled } | Select-Object -First 1
        if (-not $button) { continue }
        "Press: $name"
        try { $button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke() } catch { "$_" }
        break
    }
}
Start-Sleep 5
$now = "v" + (& $app --version).Split(' ')[1]
"Installed now: $now, running: $(@(Get-Process opendive -ErrorAction Ignore).Count)"
if ($now -ne $latest) { throw "Expected $latest" }
if (-not (Get-Process opendive -ErrorAction Ignore)) { throw 'It did not start again' }
'UPDATE PASS'
