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
# Tampoco se puede borrar mientras sea la única copia, como pasa al cambiar de versión. Con otro enlace, sí.
$kept = 'target\release\en-uso'
New-Item -ItemType Directory -Force $kept | Out-Null
Get-ChildItem $kept -Filter *.exe | Remove-Item -Force -ErrorAction SilentlyContinue
foreach ($file in Get-ChildItem 'target\release\velora-*.exe' -ErrorAction SilentlyContinue) {
    try { [IO.File]::Open($file.FullName, 'Open', 'ReadWrite').Close() }
    catch { New-Item -ItemType HardLink -Path "$kept\$($file.BaseName)-$(Get-Date -Format HHmmssfff).exe" -Target $file.FullName | Out-Null }
}
$ErrorActionPreference = 'Continue'
cargo build --release
if ($LASTEXITCODE) { exit $LASTEXITCODE }
# Los programas no llevan la versión dentro: la dice un archivo que está a su lado.
$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^release = "(.+?)"').Groups[1].Value
$mark = Start-Process target\release\velora-setup.exe "--mark target\release $version" -Wait -PassThru -NoNewWindow
exit $mark.ExitCode
