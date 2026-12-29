# Reúne las licencias de las librerías que van dentro de los programas, en velora-core\licenses. El instalador lleva
# ese archivo, porque todas piden que su aviso acompañe a lo que se hace con ellas. Lo llama installer.ps1.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$out = 'velora-core\licenses\velora-libraries-license.txt'
$utf8 = New-Object Text.UTF8Encoding $false
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$HOME\.cargo" }
$lines = cargo tree --workspace --locked -e normal --target x86_64-pc-windows-msvc --prefix none --format '{p}|{l}|{r}'
if ($LASTEXITCODE) { throw 'cargo tree' }
$crates = $lines | Where-Object { $_ -and $_ -notmatch '\(.*[\\/]velora-' } | ForEach-Object { $_ -replace ' \(\*\)$', '' -replace ' \(proc-macro\)', '' } | Sort-Object -Unique
# Quien da a elegir, se usa con la MIT, que es la que nombra a sus autores.
function Read-License([string]$Folder, [string]$License) {
    $files = Get-ChildItem $Folder -File | Where-Object Name -Match '^(licen[sc]e|copying|unlicense|notice)'
    $wanted = @($files | Where-Object Name -Match 'mit')
    if (-not $wanted) { $wanted = @($files | Where-Object Name -NotMatch 'apache|unlicense') }
    if (-not $wanted) { $wanted = @($files) }
    $wanted = @($wanted) + @($files | Where-Object Name -Match 'unicode|notice|-isc') | Select-Object -Unique
    if (-not $wanted) {
        # Las que no la llevan en su paquete, copiadas de su repositorio.
        $kept = "$PSScriptRoot\velora-core\licenses\missing\$((Split-Path $Folder -Leaf) -replace '-\d[^-]*$', '').txt"
        if (-not (Test-Path $kept)) { throw "$Folder no trae su licencia" }
        $wanted = @(Get-Item $kept)
    }
    ($wanted | ForEach-Object { [IO.File]::ReadAllText($_.FullName).Replace("`r`n", "`n").Trim() }) -join "`n`n"
}
$texts = [ordered]@{}
foreach ($crate in $crates) {
    $what, $license, $page = $crate -split '\|'
    $name, $version = $what -split ' v?'
    $folder = Get-ChildItem "$cargo\registry\src\*\$name-$version" -Directory | Select-Object -First 1
    if (-not $folder) { throw "No encuentro $name $version" }
    $text = Read-License $folder.FullName $license
    if (-not $texts.Contains($text)) { $texts[$text] = @() }
    $texts[$text] += "$name $version  ($license)  $page"
}
$std = "$(rustc --print sysroot)\share\doc\rust\licenses\MIT.txt"
if (Test-Path $std) {
    $text = "The Rust standard library`nCopyright (c) The Rust Project Contributors`n`n" + [IO.File]::ReadAllText($std).Replace("`r`n", "`n").Trim()
    $texts[$text] = @("Rust standard library  (MIT OR Apache-2.0)  https://github.com/rust-lang/rust")
}
$rule = '-' * 80
$body = @(
    'Velora Desktop is free software under the GNU General Public License, version 3 or later. It comes without any'
    'warranty. The licence is in velora-desktop-license.txt, and the source code in'
    'https://github.com/remdph/velora-desktop', ''
    'FFmpeg and PDFium come beside it, each with its own: velora-ffmpeg-license.txt and velora-pdfium-license.txt.', ''
    'The programs of Velora are made with these libraries. Each one belongs to its authors and has its own licence:', ''
)
$body += $texts.Values | ForEach-Object { $_ } | Sort-Object | ForEach-Object { "  $_" }
foreach ($text in $texts.Keys) { $body += '', $rule, ''; $body += $texts[$text]; $body += '', $text }
$new = ($body -join "`n") + "`n"
if (-not (Test-Path $out) -or [IO.File]::ReadAllText((Resolve-Path $out)) -ne $new) { [IO.File]::WriteAllText("$PSScriptRoot\$out", $new, $utf8); "$out actualizado" }
"$($crates.Count) librerías"
