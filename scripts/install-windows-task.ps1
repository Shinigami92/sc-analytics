#Requires -RunAsAdministrator
<#
.SYNOPSIS
    Installs sc-analytics as a scheduled task that starts at boot and runs in the background.

.DESCRIPTION
    Copies the release build to the install folder, then registers the task "sc-analytics".
    The task runs as SYSTEM with no window, starts at system startup, has no time limit,
    and restarts every minute if the exporter exits. Run it again after a rebuild to update.

    Remove it with:  .\scripts\install-windows-task.ps1 -Uninstall

.EXAMPLE
    .\scripts\install-windows-task.ps1 -PassphraseFile "$env:APPDATA\sc-analytics\passphrase.txt"
#>
param(
    # The file that holds the telemetry passphrase. Needs an absolute path: the task runs as SYSTEM.
    [string] $PassphraseFile = (Join-Path $env:APPDATA 'sc-analytics\passphrase.txt'),
    # The address of the /metrics endpoint. 0.0.0.0 lets Prometheus on another computer scrape it.
    [string] $Listen = '0.0.0.0:9942',
    # Where the exporter is copied to, so that a rebuild doesn't fight a running exe.
    [string] $InstallDir = (Join-Path $env:ProgramFiles 'sc-analytics'),
    # Where the exporter writes its log.
    [string] $LogFile = (Join-Path $env:ProgramData 'sc-analytics\sc-analytics.log'),
    [switch] $Uninstall
)

$ErrorActionPreference = 'Stop'
$TaskName = 'sc-analytics'

if (Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue) {
    Stop-ScheduledTask -TaskName $TaskName
    Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false
    Write-Host "Removed the scheduled task $TaskName."
}
# Also stop an exporter started by hand, so the port and the exe are free.
Get-Process -Name 'sc-analytics' -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1

if ($Uninstall) {
    Write-Host "Uninstalled. $InstallDir and $LogFile were left in place."
    return
}

$PassphraseFile = [System.IO.Path]::GetFullPath($PassphraseFile)
if (-not (Test-Path -LiteralPath $PassphraseFile)) {
    throw "Passphrase file not found: $PassphraseFile"
}

$Source = Join-Path $PSScriptRoot '..\target\release\sc-analytics.exe'
if (-not (Test-Path -LiteralPath $Source)) {
    throw "Build first: cargo build --release ($Source not found)"
}
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$Exe = Join-Path $InstallDir 'sc-analytics.exe'
Copy-Item -LiteralPath $Source -Destination $Exe -Force

$Arguments = "--passphrase-file `"$PassphraseFile`" --listen $Listen --log-file `"$LogFile`""
$Action = New-ScheduledTaskAction -Execute $Exe -Argument $Arguments -WorkingDirectory $InstallDir
$Trigger = New-ScheduledTaskTrigger -AtStartup
$Principal = New-ScheduledTaskPrincipal -UserId 'SYSTEM' -LogonType ServiceAccount -RunLevel Limited
$Settings = New-ScheduledTaskSettingsSet `
    -ExecutionTimeLimit ([TimeSpan]::Zero) `
    -RestartCount 999 -RestartInterval (New-TimeSpan -Minutes 1) `
    -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
    -StartWhenAvailable -MultipleInstances IgnoreNew

Register-ScheduledTask -TaskName $TaskName -Action $Action -Trigger $Trigger -Principal $Principal `
    -Settings $Settings -Description 'sc-analytics: Prometheus exporter for Star Citizen game telemetry (unofficial).' |
    Out-Null
Start-ScheduledTask -TaskName $TaskName
Start-Sleep -Seconds 2

$Info = Get-ScheduledTask -TaskName $TaskName
Write-Host "Installed $Exe"
Write-Host "Task state: $($Info.State). Log: $LogFile"
Write-Host "Metrics: http://localhost:$($Listen.Split(':')[-1])/metrics"
