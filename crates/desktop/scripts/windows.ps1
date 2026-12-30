param([string]$Version, [string]$Stage, [string]$Output)
$ErrorActionPreference = 'Stop'
$rc = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\rc.exe" |
    Sort-Object FullName -Descending | Select-Object -First 1
if (!$rc) { throw 'Install the Windows 10 or 11 SDK to build the app icons.' }
$numeric = ($Version -split '-')[0] + '.0'
$icon = (Resolve-Path '../../frontend/public/monoize.ico').Path.Replace('\','\\')

foreach ($binary in 'monoize-desktop', 'monoize-lite') {
    $title = if ($binary -eq 'monoize-desktop') { 'Monoize' } else { 'Monoize Lite' }
    $manifest = if ($binary -eq 'monoize-desktop') { 'Cargo.toml' } else { '../../Cargo.toml' }
    $res = Join-Path $Stage "$binary.res"
    @"
1 ICON "$icon"
1 VERSIONINFO
FILEVERSION $($numeric.Replace('.',','))
PRODUCTVERSION $($numeric.Replace('.',','))
FILEOS 0x40004
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "Ikaleio"
      VALUE "FileDescription", "$title"
      VALUE "FileVersion", "$Version"
      VALUE "OriginalFilename", "$binary.exe"
      VALUE "ProductName", "Monoize"
      VALUE "ProductVersion", "$Version"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"@ | Set-Content -Encoding Ascii "$res.rc"
    & $rc.FullName /nologo /fo $res "$res.rc"
    if ($LASTEXITCODE) { throw "Cannot compile $binary resources" }
    cargo rustc --release --locked --manifest-path $manifest -p $binary --bin $binary -- -C "link-arg=$res"
    if ($LASTEXITCODE) { throw "Cannot build $binary" }
}

makensis.exe /V3 "/DVERSION=$Version" "/DNUMERIC=$numeric" "/DOUTPUT=$Output" scripts\setup.nsi
if ($LASTEXITCODE) { throw 'Cannot create the Windows installer' }
