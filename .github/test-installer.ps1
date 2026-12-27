# Installs meritax, updates it by clicking through the app, tries the tray and starting with
# Windows, and uninstalls it, while a database
# is in place. It uses the real folders of the account it runs in, so it only runs on GitHub.
param(
    [Parameter(Mandatory)] [string] $Setup,
    # A folder with the packages of a newer version, and that version.
    [Parameter(Mandatory)] [string] $Updates,
    [Parameter(Mandatory)] [string] $NewVersion
)
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'This test removes an installed meritax. It only runs on GitHub.' }

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

function Wait-Until([string] $What, [scriptblock] $Condition) {
    foreach ($i in 1..60) {
        $result = & $Condition
        if ($result) { return $result }
        Start-Sleep 1
    }
    throw "timed out: $What"
}

function Get-Window {
    Get-Process meritax -ErrorAction Ignore | Where-Object MainWindowTitle -ceq 'Meritax' | Select-Object -First 1
}

# The control with this name that supports the pattern.
function Find-Control([string] $Name, $Pattern) {
    $byName = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    Wait-Until "control '$Name'" {
        $window = Get-Window
        if ($window) {
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($window.MainWindowHandle)
            $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $byName) |
                Where-Object { $_.GetSupportedPatterns().Id -contains $Pattern.Id } |
                Select-Object -First 1
        }
    }
}

function Click([string] $Name) {
    $pattern = [System.Windows.Automation.InvokePattern]::Pattern
    (Find-Control $Name $pattern).GetCurrentPattern($pattern).Invoke()
    Write-Host "clicked '$Name'"
}

function Switch-Box([string] $Name) {
    $pattern = [System.Windows.Automation.TogglePattern]::Pattern
    (Find-Control $Name $pattern).GetCurrentPattern($pattern).Toggle()
    Write-Host "switched '$Name'"
}

function Get-WindowPattern($Process) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($Process.MainWindowHandle)
    $root.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern)
}

function Minimize($Process) {
    (Get-WindowPattern $Process).SetWindowVisualState('Minimized')
}

function Get-VisualState($Process) {
    (Get-WindowPattern $Process).Current.WindowVisualState
}

$app = "$env:LOCALAPPDATA\MeritaxApp"
$data = "$env:LOCALAPPDATA\meritax"
$database = "$data\meritax.db"
# Stands for the user's backups: nothing of ours writes it again, so it must stay as it is.
New-Item "$data\backups" -ItemType Directory -Force | Out-Null
Set-Content "$data\backups\keep.txt" 'keep'

function Assert-Data([string] $After) {
    if (-not (Test-Path $database)) { throw "no database after $After" }
    if ((Get-Content "$data\backups\keep.txt") -ne 'keep') { throw "the backups changed after $After" }
    Write-Host "database and backups are in place after $After"
}

$process = Start-Process $Setup '--silent' -Wait -PassThru
if ($process.ExitCode) { throw "setup failed: $($process.ExitCode)" }

# Runners have no graphics card.
$env:SLINT_BACKEND = 'winit-software'
$env:MERITAX_UPDATES = $Updates
Start-Process "$app\current\meritax.exe"
$old = (Wait-Until 'first window' { Get-Window }).Id
Assert-Data 'the first start'

Click "Update $NewVersion beschikbaar"
Click 'Bijwerken en herstarten'
$new = Wait-Until 'window of the new version' { Get-Window | Where-Object Id -ne $old }
$installed = ([xml](Get-Content "$app\current\sq.version" -Raw)).package.metadata.version
if ($installed -ne $NewVersion) { throw "version $installed is installed, not $NewVersion" }
Assert-Data 'the update'

# Starting with Windows, and working on in the tray after minimizing.
$exe = "$app\current\meritax.exe"
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
function Get-Startup { (Get-ItemProperty $run -ErrorAction Ignore).meritax }

Click 'Beheer'
Switch-Box 'starten met Windows, in het systeemvak'
$command = Wait-Until 'startup entry' { Get-Startup }
if ($command -ne "`"$exe`" --tray") { throw "the startup entry is $command" }

function Assert-InTray([int] $Id, [string] $After) {
    Wait-Until "no window after $After" { -not (Get-Window) } | Out-Null
    Start-Sleep 3
    $running = @(Get-Process meritax -ErrorAction Ignore)
    if ($running.Count -ne 1 -or $running[0].Id -ne $Id) { throw "not just running after $After" }
    if (Get-Window) { throw "there is a window after $After" }
    Write-Host "in the tray after $After"
}

# Twice, because the window comes back from being minimized.
foreach ($time in 'first', 'second') {
    Minimize (Get-Window)
    Assert-InTray $new.Id "minimizing for the $time time"
    Start-Process $exe
    Wait-Until 'the window of the running app' { Get-Window | Where-Object Id -eq $new.Id } | Out-Null
    Start-Sleep 2
    $window = Get-Window
    if (-not $window -or (Get-VisualState $window) -eq 'Minimized') { throw 'the window did not stay' }
}

Stop-Process $new
$new.WaitForExit()
# What Windows does at sign-in, twice.
$hidden = Start-Process $exe '--tray' -PassThru
Assert-InTray $hidden.Id 'signing in'
Start-Process $exe '--tray'
Assert-InTray $hidden.Id 'a second quiet start'
Get-ChildItem 'HKCU:\Control Panel\NotifyIconSettings' -ErrorAction Ignore | Get-ItemProperty |
    Where-Object ExecutablePath -like '*meritax.exe' | Format-List ExecutablePath, InitialTooltip
Start-Process $exe
$window = Wait-Until 'the window after signing in' { Get-Window | Where-Object Id -eq $hidden.Id }

$window.CloseMainWindow() | Out-Null
if (-not $hidden.WaitForExit(20000)) { throw 'closing did not end the app' }
Write-Host 'closing ends the app'

Start-Process "$app\Update.exe" 'uninstall', '--silent' -Wait
if (Test-Path "$app\current") { throw 'uninstalling left the app behind' }
if (Get-Startup) { throw 'uninstalling left the startup entry behind' }
Assert-Data 'uninstalling'
