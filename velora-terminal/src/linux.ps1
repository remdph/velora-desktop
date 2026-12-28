# Velora: PowerShell con aspecto de Linux. Solo vive en esta ventana: no toca tu perfil ni el sistema.
# Lo que cambia se elige en Settings > Terminal, y llega aquí en variables VELORA_*.

$global:VeloraShell = @{ Last = -1; Started = $false; Prompt = $env:VELORA_PROMPT; Own = $function:prompt }
$private:utf8 = New-Object Text.UTF8Encoding $false
try { [Console]::OutputEncoding = $utf8; [Console]::InputEncoding = $utf8 } catch {}
$global:OutputEncoding = $utf8
$env:TERM = 'xterm-256color'
$env:COLORTERM = 'truecolor'
if (-not $env:LANG) { $env:LANG = 'C.UTF-8' }
$env:LS_COLORS = 'di=1;34:ln=1;36:so=1;35:pi=33:ex=1;32:*.exe=1;32:*.cmd=1;32:*.bat=1;32:*.ps1=1;32:*.sh=1;32:*.zip=1;31:*.7z=1;31:*.rar=1;31:*.gz=1;31:*.tar=1;31:*.png=1;35:*.jpg=1;35:*.jpeg=1;35:*.gif=1;35:*.svg=1;35:*.mp4=1;35:*.mkv=1;35:*.mp3=0;36:*.wav=0;36:*.flac=0;36'

# --- El indicador -----------------------------------------------------------------------------------------

function global:Get-VeloraPath {
    $private:at = $executionContext.SessionState.Path.CurrentLocation
    if ($at.Provider.Name -ne 'FileSystem') { return $at.Path }
    $private:path = $at.ProviderPath
    if ($path -eq $HOME) { return '~' }
    if ($path.StartsWith("$HOME\", [StringComparison]::OrdinalIgnoreCase)) { $path = '~' + $path.Substring($HOME.Length) }
    elseif ($path -match '^([A-Za-z]):(.*)$') { $path = '/' + $Matches[1].ToLower() + $Matches[2].TrimEnd('\') }
    $path.Replace('\', '/')
}

# La rama se lee del propio repositorio: llamar a git en cada línea se notaría.
function global:Get-VeloraBranch {
    $private:dir = $executionContext.SessionState.Path.CurrentFileSystemLocation.ProviderPath
    while ($dir) {
        $private:git = [IO.Path]::Combine($dir, '.git')
        if ([IO.File]::Exists($git)) {
            $private:link = [IO.File]::ReadAllText($git).Trim() -replace '^gitdir:\s*', ''
            $git = [IO.Path]::Combine($dir, $link)
        }
        $private:head = [IO.Path]::Combine($git, 'HEAD')
        if ([IO.File]::Exists($head)) {
            $private:text = [IO.File]::ReadAllText($head).Trim()
            if ($text -match '^ref: refs/heads/(.+)$') { return $Matches[1] }
            return $text.Substring(0, [Math]::Min(7, $text.Length))
        }
        $dir = [IO.Path]::GetDirectoryName($dir)
    }
}

$global:VeloraShell.Admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)

function global:prompt {
    # Lo primero, porque cualquier otra orden lo cambiaría.
    $private:ok = $?
    $private:code = $global:LASTEXITCODE
    $private:v = $global:VeloraShell
    $private:e = [string][char]27
    $private:b = [string][char]7
    if ($v.Code) { $ok = $false; $code = $v.Code }
    $v.Code = 0
    $private:last = Get-History -Count 1
    $private:marks = ''
    if ($last -and $last.Id -ne $v.Last) {
        $private:result = if ($ok) { 0 } elseif ($code) { $code } else { 1 }
        $marks = "$e]133;D;$result$b"
        $v.Last = $last.Id
    } elseif ($v.Started) { $marks = "$e]133;D$b" }
    $v.Started = $true
    $private:folder = $executionContext.SessionState.Path.CurrentLocation
    if ($folder.Provider.Name -eq 'FileSystem') { $marks += "$e]9;9;$($folder.ProviderPath)$b" }
    $private:where = Get-VeloraPath
    $private:branch = Get-VeloraBranch
    $private:sign = if ($v.Admin) { '#' } else { '$' }
    $private:text = switch ($v.Prompt) {
        'own' { (& $v.Own | Out-String).TrimEnd("`r", "`n") }
        'short' {
            $private:tail = if ($where.Length -gt 1) { $where.Substring($where.LastIndexOf('/') + 1) } else { $where }
            if ($branch) { $tail += "$e[0;90m on $e[0;35m$branch" }
            $private:arrow = if ($ok) { '32' } else { '31' }
            "$e[1;34m$tail $e[1;${arrow}m$([char]0x276F)$e[0m "
        }
        default {
            $private:color = if ($v.Admin) { '31' } else { '32' }
            if ($branch) { $branch = "$e[0;33m ($branch)" }
            "$e[1;${color}m$($env:USERNAME.ToLower())@$($env:COMPUTERNAME.ToLower())$e[0m:$e[1;34m$where$branch$e[0m$sign "
        }
    }
    $global:LASTEXITCODE = $code
    "$marks$e]133;A$b$text$e]133;B$b"
}

# --- La línea que se escribe ------------------------------------------------------------------------------

if (Get-Module PSReadLine) {
    $private:e = [string][char]27
    Set-PSReadLineOption -EditMode Emacs -BellStyle None -HistoryNoDuplicates -HistorySearchCursorMovesToEnd -ContinuationPrompt '> '
    Set-PSReadLineOption -Colors @{
        Command = "$e[92m"; Parameter = "$e[36m"; Operator = "$e[37m"; Variable = "$e[96m"; String = "$e[33m"
        Number = "$e[95m"; Type = "$e[94m"; Keyword = "$e[35m"; Comment = "$e[90m"; Member = "$e[37m"; Error = "$e[91m"
    }
    # Las pruebas no deben quedar entre tus comandos.
    if ($env:VELORA_NO_HISTORY) { Set-PSReadLineOption -HistorySaveStyle SaveNothing }
    Set-PSReadLineKeyHandler -Key Tab -Function MenuComplete
    Set-PSReadLineKeyHandler -Key UpArrow -Function HistorySearchBackward
    Set-PSReadLineKeyHandler -Key DownArrow -Function HistorySearchForward
    Set-PSReadLineKeyHandler -Key Ctrl+LeftArrow -Function BackwardWord
    Set-PSReadLineKeyHandler -Key Ctrl+RightArrow -Function ForwardWord
    Set-PSReadLineKeyHandler -Key Ctrl+Backspace -Function BackwardKillWord
    Set-PSReadLineKeyHandler -Key Ctrl+Delete -Function KillWord
    Set-PSReadLineKeyHandler -Key Ctrl+z -Function Undo
    Set-PSReadLineKeyHandler -Key Shift+Enter -Function AddLine

    # El terminal necesita saber cuándo empieza a ejecutarse la orden.
    $global:VeloraShell.ReadLine = $function:PSConsoleHostReadLine
    function global:PSConsoleHostReadLine {
        $private:line = & $global:VeloraShell.ReadLine
        [Console]::Write([string][char]27 + ']133;C' + [char]7)
        $line
    }
}

# --- Los comandos de Linux --------------------------------------------------------------------------------

if ($env:VELORA_LINUX -eq '1') {
    # Git para Windows trae los de verdad.
    $private:bin = @(
        (Get-Command git.exe -ErrorAction SilentlyContinue | Select-Object -First 1 | ForEach-Object { Join-Path (Split-Path (Split-Path $_.Source)) 'usr\bin' }),
        "$env:ProgramFiles\Git\usr\bin", "$env:LOCALAPPDATA\Programs\Git\usr\bin"
    ) | Where-Object { $_ -and (Test-Path (Join-Path $_ 'ls.exe')) } | Select-Object -First 1

    # Los de PowerShell con el mismo nombre: se usan si se les habla como a ellos.
    $global:VeloraShell.Native = @{
        ls = 'Get-ChildItem'; cat = 'Get-Content'; cp = 'Copy-Item'; mv = 'Move-Item'; rm = 'Remove-Item'; rmdir = 'Remove-Item'
    }

    function global:Invoke-VeloraTool([string]$Name, [string]$Exe, [object[]]$Always, [object[]]$Given, $Invocation, $Piped) {
        $private:native = $global:VeloraShell.Native[$Name]
        $private:words = @($Given | Where-Object { $_ -is [string] })
        $private:cmdlet = $native -and (
            ($words -cmatch '^-[A-Z][a-z]{2,}').Count -or
            # Lo que sigue en la tubería espera objetos, y no texto.
            ($Name -eq 'ls' -and $Invocation.PipelinePosition -lt $Invocation.PipelineLength -and
                $Invocation.Line.Substring([Math]::Max(0, $Invocation.OffsetInLine - 1)) -match '^[^;|]*\|\s*(%|\?|where|foreach|select|sort|measure|group|ft|fl|format-|out-(?!host)|export-|convertto-)')
        )
        if ($cmdlet) {
            # Los parámetros llegan sueltos, y así PowerShell los vuelve a leer.
            $private:line = $native + ' ' + (@($Given | ForEach-Object { if ($_ -is [string] -and $_ -cmatch '^-[A-Za-z]+:?$') { $_ } else { "'" + ([string]$_).Replace("'", "''") + "'" } }) -join ' ')
            return Invoke-Expression $line
        }
        $private:ready = @($Always) + @(foreach ($word in $Given) {
            if ($word -isnot [string]) { $word; continue }
            if ($word -eq '~' -or $word.StartsWith('~/') -or $word.StartsWith('~\')) { $word = $HOME + $word.Substring(1) }
            if ($word.Contains('\') -and (Test-Path -LiteralPath $word -ErrorAction SilentlyContinue)) { $word = $word.Replace('\', '/') }
            $word
        })
        if ($Invocation.ExpectingInput) { $Piped | & $Exe @ready } else { & $Exe @ready }
        # Una función siempre acaba bien para PowerShell: el indicador mira esto.
        $global:VeloraShell.Code = $LASTEXITCODE
    }

    function private:Add-Tool([string]$Name, [string]$Exe, [string[]]$Always = @()) {
        $private:fixed = ($Always | ForEach-Object { "'$_'" }) -join ','
        $private:body = "Invoke-VeloraTool '$Name' '$($Exe.Replace("'", "''"))' @($fixed) `$args `$MyInvocation `$input"
        Set-Item "function:global:$Name" ([scriptblock]::Create($body))
    }

    # Aquí y no en una función: dentro de una solo se quitaría su copia.
    foreach ($name in 'ls', 'cat', 'cp', 'mv', 'rm', 'rmdir') {
        if ($bin -and (Test-Path "alias:$name")) { Remove-Item "alias:$name" -Force -ErrorAction SilentlyContinue }
    }

    if ($bin) {
        $private:ls = Join-Path $bin 'ls.exe'
        # Archivos del sistema que Windows esconde y Linux no conoce.
        $private:look = '--color=auto', '--group-directories-first', '--ignore=NTUSER*', '--ignore=ntuser*', '--ignore=desktop.ini', '--ignore=$RECYCLE.BIN', '--ignore=System Volume Information'
        Add-Tool ls $ls $look
        Add-Tool ll $ls ($look + '-lhF')
        Add-Tool la $ls ($look + '-A')
        Add-Tool l $ls ($look + '-CF')
        Add-Tool grep (Join-Path $bin 'grep.exe') '--color=auto'
        foreach ($name in 'cat', 'cp', 'mv', 'rm', 'rmdir', 'mkdir', 'sed', 'awk', 'head', 'tail', 'touch', 'which', 'find', 'wc', 'less',
            'du', 'df', 'uname', 'chmod', 'ln', 'tr', 'cut', 'uniq', 'xargs', 'file', 'stat', 'nano', 'vim', 'basename', 'dirname', 'seq',
            'id', 'md5sum', 'sha256sum', 'base64', 'od', 'tac', 'nl', 'paste', 'column', 'printf', 'realpath', 'readlink', 'truncate') {
            $private:exe = Join-Path $bin "$name.exe"
            if (Test-Path $exe) { Add-Tool $name $exe }
        }
        if (Test-Path (Join-Path $bin 'vim.exe')) { Add-Tool vi (Join-Path $bin 'vim.exe') }
        # Los demás, por si un programa los busca. Al final, para no tapar los de Windows.
        $env:Path = $env:Path.TrimEnd(';') + ';' + $bin
        $env:PAGER = 'less'
        # Lo que cabe en la pantalla no necesita pasar páginas.
        $env:LESS = '-FRX'
    } else {
        if (Test-Path alias:ls) { Remove-Item alias:ls -Force }
        function global:ls {
            $private:e = [string][char]27
            $private:all = @(Get-ChildItem @args | Sort-Object { -not $_.PSIsContainer }, Name)
            if ($MyInvocation.PipelinePosition -lt $MyInvocation.PipelineLength) { return $all }
            if (-not $all) { return }
            $private:wide = ($all | ForEach-Object { $_.Name.Length } | Measure-Object -Maximum).Maximum + 2
            $private:columns = [Math]::Max(1, [Math]::Floor([Console]::WindowWidth / $wide))
            $private:rows = [Math]::Ceiling($all.Count / $columns)
            for ($r = 0; $r -lt $rows; $r++) {
                (@(for ($c = $r; $c -lt $all.Count; $c += $rows) {
                    $private:item = $all[$c]
                    $private:color = if ($item.PSIsContainer) { '1;34' } elseif ($item.Extension -match '^\.(exe|cmd|bat|ps1)$') { '1;32' } else { '0' }
                    "$e[${color}m$($item.Name)$e[0m" + ' ' * ($wide - $item.Name.Length)
                }) -join '').TrimEnd()
            }
        }
        # Las opciones como en Linux: '-n 5', '-n5', '-5' y '-in'.
        function global:Get-VeloraWords([object[]]$Given, [string]$Valued) {
            $private:o = @{ Words = @() }
            for ($i = 0; $i -lt $Given.Count; $i++) {
                $private:word = "$($Given[$i])"
                if ($word -match '^-(\d+)$') { $o['n'] = [int]$Matches[1] }
                elseif ($word -cmatch '^-([A-Za-z])(\d+)$') { $o[$Matches[1]] = [int]$Matches[2] }
                elseif ($word -cmatch '^-([A-Za-z]+)$') {
                    foreach ($letter in $Matches[1].ToCharArray()) { $o["$letter"] = $true }
                    if ($Valued.Contains("$letter") -and $i + 1 -lt $Given.Count) { $i++; $o["$letter"] = $Given[$i] }
                } else { $o.Words += $word }
            }
            $o
        }
        function global:ll {
            $private:e = [string][char]27
            $private:all = @(Get-ChildItem @args | Sort-Object { -not $_.PSIsContainer }, Name)
            if ($MyInvocation.PipelinePosition -lt $MyInvocation.PipelineLength) { return $all }
            foreach ($item in $all) {
                $private:size = if ($item.PSIsContainer) { '-' } elseif ($item.Length -ge 1GB) { '{0:0.0}G' -f ($item.Length / 1GB) } elseif ($item.Length -ge 1MB) { '{0:0.0}M' -f ($item.Length / 1MB) } elseif ($item.Length -ge 1KB) { '{0:0}K' -f ($item.Length / 1KB) } else { "$($item.Length)" }
                $private:name = if ($item.PSIsContainer) { "$e[1;34m$($item.Name)$e[0m/" } elseif ($item.Extension -match '^\.(exe|cmd|bat|ps1)$') { "$e[1;32m$($item.Name)$e[0m*" } else { $item.Name }
                $private:kind = $(if ($item.PSIsContainer) { 'd' } else { '-' }) + $(if ($item.IsReadOnly) { 'r-' } else { 'rw' })
                '{0} {1,6} {2:MMM dd HH:mm} {3}' -f $kind, $size, $item.LastWriteTime, $name
            }
        }
        function global:la { ls -Force @args }
        function global:grep {
            $private:piped = @($input)
            $private:o = Get-VeloraWords $args 'e'
            $private:pattern, $private:files = if ($o.e) { @($o.e) + $o.Words } else { $o.Words }
            if (-not $pattern) { return 'grep [-i] [-v] [-n] [-r] [-w] [-F] [-c] [-l] PATTERN [FILE...]' }
            if ($o.F) { $pattern = [regex]::Escape($pattern) }
            if ($o.w) { $pattern = "\b(?:$pattern)\b" }
            $private:how = @{ Pattern = $pattern; CaseSensitive = -not $o.i; NotMatch = [bool]$o.v; AllMatches = -not $o.v }
            if ($o.r -and -not $files) { $files = '.' }
            $private:from = @(foreach ($file in $files) { if ($o.r) { Get-ChildItem $file -Recurse -File -ErrorAction SilentlyContinue } else { Get-Item $file } })
            $private:found = if ($files) { @($from | Select-String @how) } else { @($piped | Out-String -Stream | Select-String @how) }
            $global:VeloraShell.Code = if ($found) { 0 } else { 1 }
            if ($o.c) { return $found.Count }
            $private:shown = { param($path) $path = (Resolve-Path -LiteralPath $path -Relative).Replace('\', '/'); $path -replace '^\./' }
            if ($o.l) { return $found | ForEach-Object Path | Select-Object -Unique | ForEach-Object { & $shown $_ } }
            $private:e = [string][char]27
            $private:last = $MyInvocation.PipelinePosition -eq $MyInvocation.PipelineLength
            foreach ($one in $found) {
                $private:line = $one.Line
                if ($last -and -not $o.v) {
                    for ($m = $one.Matches.Count - 1; $m -ge 0; $m--) {
                        $private:hit = $one.Matches[$m]
                        $line = $line.Substring(0, $hit.Index) + "$e[1;31m$($hit.Value)$e[0m" + $line.Substring($hit.Index + $hit.Length)
                    }
                }
                $(if ($from.Count -gt 1) { "$(& $shown $one.Path):" }) + $(if ($o.n) { "$($one.LineNumber):" }) + $line
            }
        }
        function global:head {
            $private:piped = @($input)
            $private:o = Get-VeloraWords $args 'n'
            $private:many = if ($o.n) { [int]$o.n } else { 10 }
            if ($o.Words) { $o.Words | ForEach-Object { Get-Content $_ -TotalCount $many } } else { $piped | Select-Object -First $many }
        }
        function global:tail {
            $private:piped = @($input)
            $private:o = Get-VeloraWords $args 'n'
            $private:many = if ($o.n) { [int]$o.n } else { 10 }
            if ($o.Words) { $o.Words | ForEach-Object { Get-Content $_ -Tail $many -Wait:([bool]$o.f) } } else { $piped | Select-Object -Last $many }
        }
        function global:wc {
            $private:piped = @($input)
            $private:o = Get-VeloraWords $args ''
            $private:text = if ($o.Words) { @($o.Words | ForEach-Object { Get-Content $_ }) } else { @($piped | Out-String -Stream) }
            $private:counted = $text | Measure-Object -Line -Word -Character
            $private:three = $text.Count, $counted.Words, ($counted.Characters + $text.Count)
            if ($o.l) { $three[0] } elseif ($o.w) { $three[1] } elseif ($o.c -or $o.m) { $three[2] } else { ($three + $o.Words) -join ' ' }
        }
        function global:touch { foreach ($f in $args) { if (Test-Path $f) { (Get-Item $f).LastWriteTime = Get-Date } else { New-Item -ItemType File $f | Out-Null } } }
        function global:which { (Get-Command $args[0] -ErrorAction SilentlyContinue).Source }
    }

    # En Linux, todo en una línea.
    if (Test-Path alias:echo) { Remove-Item alias:echo -Force -ErrorAction SilentlyContinue }
    function global:echo {
        $private:words = @($args)
        if ($MyInvocation.ExpectingInput -or ($words | Where-Object { $_ -isnot [string] -and $_ -isnot [ValueType] })) { return Write-Output @args }
        $private:whole = $true
        if ($words.Count -and $words[0] -ceq '-n') { $whole = $false; $words = @($words | Select-Object -Skip 1) }
        if ($words.Count -and $words[0] -ceq '-e') { $words = @($words | Select-Object -Skip 1 | ForEach-Object { "$_".Replace('\n', "`n").Replace('\t', "`t") }) }
        if ($whole) { $words -join ' ' } else { Write-Host ($words -join ' ') -NoNewline }
    }
    function global:.. { Set-Location .. }
    function global:... { Set-Location ../.. }
    function global:export { foreach ($pair in $args) { $name, $value = "$pair" -split '=', 2; Set-Item "env:$name" $value } }
    function global:unset { foreach ($name in $args) { Remove-Item "env:$name" -ErrorAction SilentlyContinue } }
    function global:env { if ($args) { & cmd.exe /c "set $args" } else { Get-ChildItem env: | ForEach-Object { "$($_.Name)=$($_.Value)" } } }
    function global:source([string]$Path) { . $Path }
    function global:open { if ($args) { Start-Process "$args" } else { Start-Process . } }
    Set-Alias -Scope Global xdg-open open
    if (-not (Get-Command sudo.exe -ErrorAction SilentlyContinue)) {
        function global:sudo {
            $private:line = ($args | ForEach-Object { if ("$_" -match '\s') { "'$_'" } else { "$_" } }) -join ' '
            Start-Process powershell.exe -Verb RunAs -WorkingDirectory $PWD.ProviderPath -ArgumentList '-NoLogo', '-NoExit', '-Command', $line
        }
    }
    # Lo que se le pide a apt lo hace winget.
    function global:apt {
        $private:verb, $private:rest = $args
        $private:known = @{ install = 'install'; remove = 'uninstall'; purge = 'uninstall'; search = 'search'; show = 'show'; list = 'list'; upgrade = 'upgrade'; update = 'source update' }
        if (-not $known["$verb"]) { return 'apt install | remove | search | show | list | update | upgrade' }
        $private:words = @($known["$verb"] -split ' ') + @($rest)
        if ($verb -eq 'upgrade' -and -not $rest) { $words += '--all' }
        & winget.exe @words
    }
    Set-Alias -Scope Global apt-get apt
    if (Test-Path alias:history) { Remove-Item alias:history -Force }
    function global:history {
        $private:n = 0
        $private:lines = @(Get-Content (Get-PSReadLineOption).HistorySavePath -ErrorAction SilentlyContinue)
        $private:from = if ($args) { [Math]::Max(0, $lines.Count - [int]$args[0]) } else { 0 }
        foreach ($line in $lines) { if (++$n -gt $from) { '{0,5}  {1}' -f $n, $line } }
    }
}
$global:Error.Clear()
$global:LASTEXITCODE = 0
