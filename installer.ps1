# Prepara el instalador, un solo archivo con todos los programas dentro.
#
#   .\installer.ps1         para probar: dist\Velora-<versión>-dev-setup.exe
#   .\installer.ps1 -Public para publicar: dist\public\Velora-<versión>-setup.exe
param([switch]$Public)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

& powershell -NoProfile -ExecutionPolicy Bypass -File licenses.ps1
if ($LASTEXITCODE) { exit $LASTEXITCODE }
& powershell -NoProfile -ExecutionPolicy Bypass -File update.ps1
if ($LASTEXITCODE) { exit $LASTEXITCODE }

$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "(.+?)"').Groups[1].Value
$dev = if ($Public) { '' } else { '-dev' }
$folder = if ($Public) { 'dist\public' } else { 'dist' }
$programs = "$folder\programs$dev"
$installer = "$folder\Velora-$version$dev-setup.exe"
if (Test-Path $programs) { Remove-Item $programs -Recurse -Force }
New-Item -ItemType Directory -Force $programs | Out-Null
Get-ChildItem target\release\velora-*.exe | Where-Object Name -NE 'velora-setup.exe' | Copy-Item -Destination $programs
Copy-Item target\release\velora-*-license.txt $programs
Copy-Item target\release\velora-*.dll $programs
# Los símbolos se quedan aquí: con ellos se leen los informes de fallos de esta versión.
$symbols = "dist\symbols\$version"
New-Item -ItemType Directory -Force $symbols | Out-Null
Copy-Item target\release\velora*.pdb $symbols
Get-ChildItem $programs -Filter velora-*.exe | Where-Object Name -NE 'velora-ffmpeg.exe' | Copy-Item -Destination $symbols
$pack = Start-Process target\release\velora-setup.exe "--pack `"$programs`" `"$installer`"" -Wait -PassThru -NoNewWindow
if ($pack.ExitCode) { throw 'No se pudo crear el instalador' }

$hash = (Get-FileHash $installer -Algorithm SHA256).Hash.ToLower()
"$hash  $(Split-Path $installer -Leaf)`n" | Set-Content "$installer.sha256" -Encoding ascii -NoNewline
"$installer  $([Math]::Round((Get-Item $installer).Length / 1MB, 1)) MB"
"SHA-256  $hash"
