param([ValidateSet('Install', 'Remove')] $Action, [string]$InstallDir, [string]$Stage)
$ErrorActionPreference = 'Stop'
$InstallDir = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\')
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

function Lock-Lifecycle {
    $config = Join-Path $env:USERPROFILE '.config\monoize'
    [void][IO.Directory]::CreateDirectory($config)
    $lock = [IO.File]::Open("$config\lifecycle.lock", 'OpenOrCreate', 'ReadWrite', 'ReadWrite')
    $deadline = (Get-Date).AddSeconds(2)
    while ($true) {
        try { $lock.Lock(0, 1); break }
        catch [IO.IOException] {
            if ((Get-Date) -ge $deadline) {
                $lock.Dispose()
                $owner = Get-Content "$config\lifecycle.operation" -ErrorAction SilentlyContinue
                throw "Monoize is busy ($owner). Wait for it to finish and try again."
            }
            Start-Sleep -Milliseconds 100
        }
    }
    [IO.File]::WriteAllText("$config\lifecycle.operation", 'desktop installer')
    return $lock
}

function Wait-Lite($running) {
    # Task Scheduler acknowledges Stop before Windows releases the executable.
    foreach ($process in $running) {
        if (!$process.WaitForExit(15000)) { throw 'Stop the background service and try again.' }
    }
}

# Preserve the task and any custom -c path. A first install leaves service setup to the app.
function Get-BundledTask($item) {
    if (!$item) { return }
    if ($item.Actions.Execute -eq $lite) { return $item }
    $hostPath = "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe"
    $prefix = '-NoLogo -NoProfile -NonInteractive -WindowStyle Hidden -Command "& ''' + $lite.Replace("'", "''") + ''' service -c '
    if ($item.Actions.Execute -eq $hostPath -and $item.Actions.Arguments.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
        return $item
    }
}

function Assert-Managed($running, $task) {
    if ($running.Count -gt 1 -or ($running.Count -and (!$task -or $task.State -ne 'Running'))) {
        throw 'The gateway was started manually. Stop it first and try again.'
    }
}

if ($Action -eq 'Remove') {
    $registered = Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
    $owned = Get-BundledTask $registered
    $running = @(Get-Lite)
    Assert-Managed $running $owned
    $present = Test-Path -LiteralPath $lite -PathType Leaf
    if (!$registered -and $present) {
        & $lite status | Out-Null
        if (!$LASTEXITCODE) { throw 'Stop the manually started gateway before uninstalling.' }
    }
    Close-App
    if ($present -and ($owned -or !$registered)) {
        & $lite uninstall
        if ($LASTEXITCODE) { throw 'Could not restore all clients. Resolve the error before removing Monoize.' }
        Wait-Lite $running
    }
    $lock = Lock-Lifecycle
    try {
        $remaining = Get-BundledTask (Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue)
        if ($remaining) {
            if ($present) { throw 'The background service was reinstalled during removal. Try again.' }
            # A quarantined executable cannot remove its own obsolete task.
            Stop-ScheduledTask -InputObject $remaining
            Unregister-ScheduledTask -InputObject $remaining -Confirm:$false
        }
        if ($present) { Remove-Item -LiteralPath $lite -Force }
    } finally { $lock.Dispose() }
    exit 0
}

function Stop-Lite {
    if (!$task) { return }
    $running = Get-Lite
    if ((Get-ScheduledTask -TaskName $name).State -ne 'Ready') {
        Stop-ScheduledTask -InputObject $task
    }
    Wait-Lite $running
}

function Start-Lite {
    if (!$task) { return }
    Start-ScheduledTask -InputObject $task
    $end = (Get-Date).AddSeconds(20)
    do {
        Start-Sleep -Milliseconds 300
        # Piped status never checks the network for an update.
        & $lite status | Out-Null
        if (!$LASTEXITCODE) { return }
    } while ((Get-Date) -lt $end)
    throw 'The new background service did not start.'
}

# All replacements and backups are on the destination volume. Never move user files.
$replaced = @()
$closed = $false
$lock = Lock-Lifecycle
try {
    $task = Get-BundledTask (Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue)
    Assert-Managed @(Get-Lite) $task
    Close-App
    $closed = $true
    if ($task) {
        & "$Stage\monoize-lite.exe" drain
        if ($LASTEXITCODE -notin 0, 2) { throw 'Monoize could not finish running requests. The update was cancelled.' }
        if (!$LASTEXITCODE) {
            $end = (Get-Date).AddSeconds(5)
            while ((Get-Date) -lt $end -and (Get-ScheduledTask -TaskName $name).State -ne 'Ready') {
                Start-Sleep -Milliseconds 100
            }
        }
    }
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
    try {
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
    } catch { Write-Warning "Rollback failed: $_. Backups are in $Stage." }
    if ($closed) {
        try { Start-Lite } catch { Write-Warning "Cannot restart the background service: $_" }
        if ($windows) {
            try { Start-Process -FilePath $app } catch { Write-Warning "Cannot reopen Monoize: $_" }
        }
    }
    throw $reason
} finally {
    $lock.Dispose()
}
