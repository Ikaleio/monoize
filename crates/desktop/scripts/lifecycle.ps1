param([ValidateSet('Stop', 'Start', 'Remove')] $Action, [string]$InstallDir)
$ErrorActionPreference = 'Stop'
$name = 'Monoize Lite ' + [Security.Principal.WindowsIdentity]::GetCurrent().User.Value

if ($Action -ne 'Start') {
    # Closing a window merely sends Monoize to the tray. Only exit this installation.
    Get-Process -Name monoize-desktop -ErrorAction SilentlyContinue |
        Where-Object Path -eq "$InstallDir\monoize-desktop.exe" | ForEach-Object {
            $_.Kill()
            if (!$_.WaitForExit(10000)) { throw 'Quit Monoize and try again.' }
        }
}

if ($Action -eq 'Remove') {
    & "$InstallDir\monoize-lite.exe" uninstall
    if ($LASTEXITCODE) { throw 'Could not restore all clients. Resolve the error before removing Monoize.' }
    exit 0
}

# Preserve the task and any custom -c path. A first install leaves service setup to the app.
$task = Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
if (!$task -or $task.Actions.Execute -ne "$InstallDir\monoize-lite.exe") { exit 0 }
if ($Action -eq 'Start') {
    Start-ScheduledTask -InputObject $task
} else {
    $running = Get-Process -Name monoize-lite -ErrorAction SilentlyContinue |
        Where-Object Path -eq "$InstallDir\monoize-lite.exe"
    Stop-ScheduledTask -InputObject $task
    foreach ($process in $running) {
        if (!$process.WaitForExit(15000)) { throw 'Stop Monoize Lite and try again.' }
    }
}
