# Installs meritax, updates it by clicking through the app, and uninstalls it, while a database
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
    Get-Process meritax -ErrorAction Ignore | Where-Object MainWindowTitle -eq 'meritax' | Select-Object -First 1
}

function Click([string] $Name) {
    $byName = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    $button = Wait-Until "button '$Name'" {
        $window = Get-Window
        if ($window) {
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($window.MainWindowHandle)
            $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $byName) |
                Where-Object { $_.GetSupportedPatterns().Id -contains [System.Windows.Automation.InvokePattern]::Pattern.Id } |
                Select-Object -First 1
        }
    }
    $button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    Write-Host "clicked '$Name'"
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

Stop-Process $new
$new.WaitForExit()
Start-Process "$app\Update.exe" 'uninstall', '--silent' -Wait
if (Test-Path "$app\current") { throw 'uninstalling left the app behind' }
Assert-Data 'uninstalling'
