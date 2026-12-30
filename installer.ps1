# Prepara una versión. Con lo que sale se publica:
#   velora.json               la lista de archivos, con la huella de cada uno
#   Velora-<versión>.pack     los programas comprimidos; quien ya tiene alguno solo se baja los demás
#   VeloraSetup.exe           lo que descarga la gente: trae la última versión. Siempre es el mismo archivo
#   Velora-<versión>-setup.exe  todo en uno, para instalar sin conexión y para las versiones hasta la 0.4.0
#
#   .\installer.ps1         para probar, en dist\dev
#   .\installer.ps1 -Public para publicar, en dist\public\<versión>
#
# Un programa que no ha cambiado se publica otra vez tal como salió la primera, y no como acaba de compilarse. Esas
# copias están en dist\store: no hay que borrarlas.
#
# -Between recibe la carpeta con los programas antes de empaquetarlos, por si hay que hacer algo más con ellos.
param([switch]$Public, [scriptblock]$Between)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

function Invoke-Setup([string]$Words) {
    $run = Start-Process target\release\velora-setup.exe $Words -Wait -PassThru -NoNewWindow
    if ($run.ExitCode) { throw "velora-setup $Words" }
}

& powershell -NoProfile -ExecutionPolicy Bypass -File licenses.ps1
if ($LASTEXITCODE) { exit $LASTEXITCODE }
& powershell -NoProfile -ExecutionPolicy Bypass -File update.ps1
if ($LASTEXITCODE) { exit $LASTEXITCODE }

$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^release = "(.+?)"').Groups[1].Value
$out = if ($Public) { "dist\public\$version" } else { 'dist\dev' }
# Lo que solo es para probar no se guarda con lo publicado.
$store = if ($Public) { 'dist\store' } else { 'dist\dev-store' }
if (Test-Path $out) { Remove-Item $out -Recurse -Force }
$programs = "$out\programs"
New-Item -ItemType Directory -Force $programs | Out-Null

Invoke-Setup "--gather target\release $store $programs $version"
if ($Between) { & $Between (Resolve-Path $programs).Path }
Invoke-Setup "--publish target\release $store $programs $out $version"

# El lanzador se publica una sola vez. Su huella está en el repositorio, y desde entonces no vale otro.
$known = 'velora-launcher\published.sha256'
$launcher = 'dist\launcher\VeloraSetup.exe'
if (Test-Path $known) {
    $expected = (Get-Content $known -Raw).Trim()
    if (-not (Test-Path $launcher)) { throw "Falta $launcher. Descárgalo de cualquier versión publicada: es siempre el mismo." }
    if ((Get-FileHash $launcher -Algorithm SHA256).Hash.ToLower() -ne $expected) { throw "$launcher no es el que se publicó" }
    Copy-Item $launcher $out
}
else {
    Copy-Item target\release\velora-launcher.exe "$out\VeloraSetup.exe"
    'El lanzador todavía no se ha publicado: este es el que se acaba de compilar.'
}

foreach ($file in Get-ChildItem $out -File) {
    "{0,8:N1} MB  {1}  {2}" -f ($file.Length / 1MB), (Get-FileHash $file.FullName -Algorithm SHA256).Hash.ToLower(), $file.Name
}
