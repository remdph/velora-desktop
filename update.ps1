# Compila la versión release aunque Velora esté abierto. Al volver a iniciar velora-desktop.exe, la versión
# nueva sustituye a la que esté en marcha.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$build = 'target\release\build'
if (Test-Path $build) {
    # Un ejecutable en uso no se puede sobrescribir, pero sí renombrar.
    Get-ChildItem "$build\velora-*\*\out\*.en-uso*" -ErrorAction SilentlyContinue |
        Remove-Item -Force -ErrorAction SilentlyContinue
    foreach ($file in Get-ChildItem "$build\velora-*\*\out\velora_*.exe" | Where-Object Name -NotMatch 'en-uso') {
        try { [IO.File]::Open($file.FullName, 'Open', 'ReadWrite').Close() }
        catch { Rename-Item $file.FullName "$($file.BaseName).en-uso-$(Get-Date -Format HHmmssfff).exe" }
    }
}
$ErrorActionPreference = 'Continue'
cargo build --release
exit $LASTEXITCODE
