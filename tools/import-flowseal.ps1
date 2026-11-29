<#
  import-flowseal.ps1 — переносит стратегии Flowseal
  (zapret-discord-youtube 2.0.0-rc2) в наши пресеты.

  Что делает:
    - читает general*.bat из распакованного архива Flowseal;
    - вытаскивает аргументы winws2 (с учётом ^ и многострочности);
    - подставляет наши пути {ROOT}\bin, {ROOT}\lists, {ROOT}\lua;
    - переводит %GameFilterTCP% / %GameFilterUDP% в наши {GAMEFILTERTCP}/{GAMEFILTERUDP};
    - ссылки на zapret-lib.lua / zapret-antidpi.lua заменяет на версии 2.0
      (наши старые пресеты продолжают работать со старым lua);
    - пишет presets\<ИМЯ>.txt в нашем формате [meta]/[args].

  Запуск:
    powershell -ExecutionPolicy Bypass -File tools\import-flowseal.ps1 -Source <папка rc2>
#>

param(
    [Parameter(Mandatory = $true)][string]$Source,
    [string]$Root = '' 
)

$ErrorActionPreference = 'Stop'
if (-not $Root) { $Root = Split-Path -Parent $PSScriptRoot }

# нужны разборщик аргументов и логирование
. (Join-Path $Root 'core\Common.ps1')
. (Join-Path $Root 'core\Preset.ps1')
$utf8 = New-Object System.Text.UTF8Encoding($false)

# Имя .bat -> имя нашего пресета и заголовок
$map = [ordered]@{
    'general (ALT)'                 = @{ Name = 'ALT1';  Title = 'ALT: fake + fakedssplit, фулинг TCP timestamp' }
    'general (ALT2)'                = @{ Name = 'ALT2';  Title = 'ALT2: fake + multisplit, повторы 8' }
    'general (ALT3)'                = @{ Name = 'ALT3';  Title = 'ALT3: fake + hostfakesplit' }
    'general (ALT4)'                = @{ Name = 'ALT4';  Title = 'ALT4: fake + multisplit, повторы 6' }
    'general (ALT5)'                = @{ Name = 'ALT5';  Title = 'ALT5: syndata + multidisorder, только TCP' }
    'general (ALT6)'                = @{ Name = 'ALT6';  Title = 'ALT6: fake + multisplit, seqovl 652' }
    'general (ALT7)'                = @{ Name = 'ALT7';  Title = 'ALT7: multisplit + syndata' }
    'general (ALT8)'                = @{ Name = 'ALT8';  Title = 'ALT8: простой fake, набор блобов' }
    'general (ALT9)'                = @{ Name = 'ALT9';  Title = 'ALT9: hostfakesplit' }
    'general (ALT10)'               = @{ Name = 'ALT10'; Title = 'ALT10: простой fake, набор блобов google/sferum' }
    'general (ALT11)'               = @{ Name = 'ALT11'; Title = 'ALT11: fake + multisplit, повторы 8' }
    'general (ALT12)'               = @{ Name = 'ALT12'; Title = 'ALT12: fake + multisplit + hostfakesplit' }
    'general (ALT13)'               = @{ Name = 'ALT13'; Title = 'ALT13: fake + multisplit, seqovl + hostfakesplit' }
    'general (ALT14)'               = @{ Name = 'ALT14'; Title = 'ALT14: fake + fake bundle, новый вариант' }
    'general (EXP)'                 = @{ Name = 'EXP';   Title = 'EXP: экспериментальный fake + multidisorder' }
    'general (FAKE TLS AUTO)'       = @{ Name = 'FAKE-TLS-AUTO';      Title = 'FAKE TLS AUTO: fake TLS + auto' }
    'general (FAKE TLS AUTO ALT)'   = @{ Name = 'FAKE-TLS-AUTO-ALT1'; Title = 'FAKE TLS AUTO ALT: fake + fakedssplit' }
    'general (FAKE TLS AUTO ALT2)'  = @{ Name = 'FAKE-TLS-AUTO-ALT2'; Title = 'FAKE TLS AUTO ALT2: fake TLS + multidisorder' }
    'general (FAKE TLS AUTO ALT3)'  = @{ Name = 'FAKE-TLS-AUTO-ALT3'; Title = 'FAKE TLS AUTO ALT3: fake + multisplit' }
    'general (FAKE TLS AUTO ALT4)'  = @{ Name = 'FAKE-TLS-AUTO-ALT4'; Title = 'FAKE TLS AUTO ALT4: fake TLS + wssize' }
    'general (SIMPLE FAKE)'         = @{ Name = 'SIMPLE-FAKE';        Title = 'SIMPLE FAKE: простой fake + hostfakesplit' }
    'general (SIMPLE FAKE ALT)'     = @{ Name = 'SIMPLE-FAKE-ALT1';   Title = 'SIMPLE FAKE ALT: простой fake, фулинг TCP' }
    'general (SIMPLE FAKE ALT2)'    = @{ Name = 'SIMPLE-FAKE-ALT2';   Title = 'SIMPLE FAKE ALT2: простой fake, фулинг badgeq' }
    'general'                       = @{ Name = 'general';            Title = 'Базовый набор: fake + multisplit по доменам' }
    'general (YouTube WS)'          = @{ Name = 'YOUTUBE-WS';         Title = 'YouTube WS: новый вариант для YouTube' }
    'general (YouTube WS2)'         = @{ Name = 'YOUTUBE-WS2';        Title = 'YouTube WS2: новый вариант, wssize_compensate' }
}

function Get-BatArgs {
    param([string]$Path)

    $text = [IO.File]::ReadAllText($Path, [Text.Encoding]::UTF8)
    $idx = $text.IndexOf('winws2.exe')
    if ($idx -lt 0) { throw "в $Path нет строки запуска winws2.exe" }

    # всё после закрывающей кавычки пути к exe
    $tail = $text.Substring($idx)
    $q = $tail.IndexOf('"')
    if ($q -lt 0) { throw "не разобрать строку запуска в $Path" }
    $tail = $tail.Substring($q + 1)

    # режем по строкам, склеиваем продолжения ^
    $lines = $tail -split "`r?`n"
    $sb = New-Object System.Text.StringBuilder
    foreach ($line in $lines) {
        $l = $line.Trim()
        if ($l -eq '') { continue }
        if ($l -match '^(echo|timeout|pause|exit|rem\b|::)') { break }
        if ($l.EndsWith('^')) { $l = $l.Substring(0, $l.Length - 1).Trim() }
        [void]$sb.Append($l + ' ')
    }
    return $sb.ToString().Trim()
}

function Convert-Tokens {
    param([string]$ArgsLine, [string]$RootPath)

    $a = $ArgsLine
    $a = $a.Replace('%BIN%',   ($RootPath + '\bin\'))
    $a = $a.Replace('%LISTS%', ($RootPath + '\lists\'))
    $a = $a.Replace('%LUA%',   ($RootPath + '\lua\'))
    $a = $a.Replace('%~dp0bin\', ($RootPath + '\bin\'))
    $a = $a.Replace('%~dp0lists\', ($RootPath + '\lists\'))
    $a = $a.Replace('%~dp0lua\', ($RootPath + '\lua\'))
    $a = $a.Replace('%GameFilterTCP%', '{GAMEFILTERTCP}')
    $a = $a.Replace('%GameFilterUDP%', '{GAMEFILTERUDP}')
    $a = $a.Replace($RootPath, '{ROOT}')

    # наши пресеты для старых профилей используют прежний lua — новые берут 2.0
    $a = $a -replace '([\\/])zapret-lib\.lua', '$1zapret-lib-2.0.lua'
    $a = $a -replace '([\\/])zapret-antidpi\.lua', '$1zapret-antidpi-2.0.lua'

    return (Split-EasyArgs $a)
}

if (-not (Test-Path -LiteralPath $Source)) { throw "Нет папки: $Source" }
$presetDir = Join-Path $Root 'presets'
if (-not (Test-Path -LiteralPath $presetDir)) { throw "Нет папки пресетов: $presetDir" }

$made = 0
foreach ($key in $map.Keys) {
    $bat = Join-Path $Source ($key + '.bat')
    if (-not (Test-Path -LiteralPath $bat)) { Write-Host ('  пропуск (нет файла): ' + $key + '.bat'); continue }

    $meta = $map[$key]
    $argsLine = Get-BatArgs -Path $bat
    $tokens = Convert-Tokens -ArgsLine $argsLine -RootPath $Root

    $sb = New-Object System.Text.StringBuilder
    [void]$sb.AppendLine('# Пресет Zapret2 Easy. Перенесён из Flowseal zapret-discord-youtube 2.0.0-rc2.')
    [void]$sb.AppendLine('# Сгенерирован tools\import-flowseal.ps1, руками не править.')
    [void]$sb.AppendLine('[meta]')
    [void]$sb.AppendLine('title = ' + $meta.Title)
    [void]$sb.AppendLine('desc  = ' + 'Источник: Flowseal 2.0.0-rc2, ' + $key)
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine('[args]')
    foreach ($tok in $tokens) {
        if ($tok -match '\s') { [void]$sb.AppendLine('"' + $tok + '"') }
        else { [void]$sb.AppendLine($tok) }
    }
    [void]$sb.AppendLine('')

    $out = Join-Path $presetDir ($meta.Name + '.txt')
    [IO.File]::WriteAllText($out, $sb.ToString(), $utf8)
    Write-Host ('  ' + $meta.Name.PadRight(24) + ' <- ' + $key + '.bat   (' + $tokens.Count + ' аргументов)')
    $made++
}

Write-Host ('Готово: пресетов обновлено/создано ' + $made)
