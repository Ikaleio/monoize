# A single script block keeps a truncated download from running a partial install.
& {
    param(
        [ValidateSet('monoize-lite', 'monoize')][string]$Product = 'monoize-lite',
        [string]$Version = 'latest'
    )
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    $Base = 'https://monoize.dev/releases'
    $Arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    if ($Arch -ne 'AMD64') { throw 'Only x64 Windows is supported.' }
    $Dir = if ($env:MONOIZE_INSTALL_DIR) { $env:MONOIZE_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Monoize\bin' }
    if (-not [IO.Path]::IsPathRooted($Dir)) { throw 'Set MONOIZE_INSTALL_DIR to an absolute path.' }
    if ($Version -eq 'latest') {
        $Version = (Invoke-RestMethod -Uri "$Base/latest.json" -TimeoutSec 30).version
    }
    $Version = $Version -creplace '^v',''
    if ($Version -cnotmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') { throw 'Expected a stable version such as v2.0.3.' }
    $Product = $Product.ToLowerInvariant()
    $Exe = "$Product.exe"
    $Dest = Join-Path $Dir $Exe
    $Previous = "$Dest.monoize-previous"
    if ([IO.File]::Exists($Previous)) {
        if ([IO.File]::Exists($Dest)) {
            Remove-Item -Force -LiteralPath $Previous -ErrorAction SilentlyContinue
        } else {
            [IO.File]::Move($Previous, $Dest)
        }
    }
    function Get-ProgramVersion([string]$Path) {
        $Result = & $Path --version
        if ($LASTEXITCODE -ne 0) { throw "Cannot identify $Path." }
        [Version]($Result -replace '^monoize ', '')
    }
    $Replace = Test-Path -LiteralPath $Dest
    if ($Replace) {
        if ((Get-Item -LiteralPath $Dest).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Refusing to replace a link: $Dest" }
        $Old = Get-ProgramVersion $Dest
        if ($Old -gt [Version]$Version) { throw "Keeping newer $Product $Old; refusing a downgrade to $Version." }
        if ($Old -eq [Version]$Version) { Write-Output "$Dest is already at $Version."; return }
    }
    $Work = Join-Path $Dir ('.monoize-' + [Guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($Work)
    try {
        $Name = "$Product-v$Version-x86_64-pc-windows-msvc"
        $Zip = Join-Path $Work "$Name.zip"
        $Check = Join-Path $Work 'checksum'
        $Url = "$Base/v$Version/$Name.zip"
        Invoke-WebRequest -UseBasicParsing -Uri "$Url.sha256" -OutFile $Check -TimeoutSec 30
        Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $Zip -TimeoutSec 600
        $Hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $Zip).Hash.ToLowerInvariant()
        if ([IO.File]::ReadAllText($Check).TrimEnd() -cne "$Hash  $Name.zip") { throw "SHA-256 check failed for $Name.zip." }
        $Staged = Join-Path $Work $Exe
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $Archive = [IO.Compression.ZipFile]::OpenRead($Zip)
        try {
            $Entry = $Archive.GetEntry("$Name/$Exe")
            if (-not $Entry) { throw 'Missing executable in archive.' }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($Entry, $Staged)
        } finally { $Archive.Dispose() }
        if ((Get-ProgramVersion $Staged) -ne [Version]$Version) { throw 'The new executable reported the wrong version.' }
        if ($Replace) { [IO.File]::Move($Dest, $Previous) }
        try {
            [IO.File]::Move($Staged, $Dest)
        } catch {
            if ($Replace) { [IO.File]::Move($Previous, $Dest) }
            throw
        }
        if ($Replace) {
            # A running service still maps the previous image. Retry cleanup next time.
            Remove-Item -Force -LiteralPath $Previous -ErrorAction SilentlyContinue
        }
    } finally {
        Remove-Item -LiteralPath $Work -Force -Recurse -ErrorAction SilentlyContinue
    }
    Write-Output "Installed $Product $Version at $Dest."
    if (($env:PATH -split ';') -notcontains $Dir) { Write-Output "Add this directory to PATH: $Dir" }
    if ($Product -eq 'monoize-lite' -and $Replace) {
        Write-Output ("If this copy starts at login, activate it with: & '" + $Dest.Replace("'", "''") + "' install")
    }
} @args
