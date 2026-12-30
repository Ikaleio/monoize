param([ValidateSet('Install', 'Remove')] $Action, [string]$InstallDir, [string]$Stage)
$ErrorActionPreference = 'Stop'
if ($env:MONOIZE_DESKTOP_TRACE) {
    Start-Transcript -Path "$env:TEMP\monoize-setup.log" -Append | Out-Null
}
$name = 'Monoize Lite ' + [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$app = "$InstallDir\monoize-desktop.exe"
$lite = "$InstallDir\monoize-lite.exe"
$windows = Get-Process -Name monoize-desktop -ErrorAction SilentlyContinue | Where-Object Path -eq $app

function Close-App {
    # Closing a window merely sends Monoize to the tray. Only exit this installation.
    foreach ($process in $windows) {
        $process.Kill()
        if (!$process.WaitForExit(10000)) { throw 'Quit Monoize and try again.' }
    }
}

function Get-Lite {
    Get-Process -Name monoize-lite -ErrorAction SilentlyContinue | Where-Object Path -eq $lite
}

function Wait-Lite($running) {
    # Task Scheduler acknowledges Stop before Windows releases the executable.
    foreach ($process in $running) {
        if (!$process.WaitForExit(15000)) { throw 'Stop Monoize Lite and try again.' }
    }
}

if ($Action -eq 'Remove') {
    Close-App
    $running = Get-Lite
    & $lite uninstall
    if ($LASTEXITCODE) { throw 'Could not restore all clients. Resolve the error before removing Monoize.' }
    Wait-Lite $running
    Remove-Item -LiteralPath $lite -Force
    exit 0
}

# Preserve the task and any custom -c path. A first install leaves service setup to the app.
$task = Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
if ($task -and $task.Actions.Execute -ne $lite) { $task = $null }

function Stop-Lite {
    if (!$task) { return }
    $running = Get-Lite
    Stop-ScheduledTask -InputObject $task
    Wait-Lite $running
}

function Start-Lite {
    if (!$task) { return }
    Start-ScheduledTask -InputObject $task
    $end = (Get-Date).AddSeconds(20)
    do {
        Start-Sleep -Milliseconds 300
        $status = Start-Process $lite -ArgumentList 'status' -WindowStyle Hidden -Wait -PassThru
        if (!$status.ExitCode) { return }
    } while ((Get-Date) -lt $end)
    throw 'The new gateway did not start.'
}

# All replacements and backups are on the destination volume. Never move user files.
$replaced = @()
try {
    Close-App
    Stop-Lite
    foreach ($file in 'monoize-desktop.exe', 'monoize-lite.exe', 'Uninstall.exe') {
        $dest = Join-Path $InstallDir $file
        if (Test-Path -LiteralPath $dest) {
            [IO.File]::Replace("$Stage\$file", $dest, "$Stage\$file.old")
        } else {
            [IO.File]::Move("$Stage\$file", $dest)
        }
        $replaced += $file
    }
    Start-Lite
    if ($windows) { Start-Process -FilePath $app }
} catch {
    $reason = $_
    if ($replaced.Count) {
        Stop-Lite
        foreach ($file in $replaced) {
            $dest = Join-Path $InstallDir $file
            if (Test-Path -LiteralPath "$Stage\$file.old") {
                [IO.File]::Replace("$Stage\$file.old", $dest, "$Stage\$file.failed")
            } else {
                [IO.File]::Delete($dest)
            }
        }
    }
    Remove-Item -LiteralPath $Stage -Recurse -Force
    Start-Lite
    if ($windows) { Start-Process -FilePath $app }
    throw $reason
}
