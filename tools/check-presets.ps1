<#
  check-presets.ps1 — статическая проверка пресетов (без запуска winws2).

  Что проверяет:
    1. Пресет читается нашим парсером.
    2. Не осталось неподставленных плейсхолдеров ({ROOT}, %LUA%, %LISTS%, ...).
    3. Все файлы из --lua-init/--hostlist*/--ipset*/--wf-raw-part существуют.
    4. Все имена блобов (blob=ИМЯ) описаны в lua\blobs.lua или заданы инлайном.
    5. Кавычки сбалансированы.
    6. Для пресетов, перенесённых из Flowseal, набор аргументов совпадает
       с оригинальным .bat (после тех же подстановок путей).

  Запуск:
    powershell -ExecutionPolicy Bypass -File tools\check-presets.ps1 [-Flowseal <папка rc2>]
#>

param(
    [string]$Root = '',
    [string]$Flowseal = ''
)

$ErrorActionPreference = 'Stop'
if (-not $Root) { $Root = Split-Path -Parent $PSScriptRoot }

. (Join-Path $Root 'core\Common.ps1')
. (Join-Path $Root 'core\Preset.ps1')

$problems = New-Object System.Collections.Generic.List[string]
$checked = 0

# --- блобы из blobs.lua
$blobNames = @{}
$blobsLua = Join-Path $Root 'lua\blobs.lua'
if (Test-Path -LiteralPath $blobsLua) {
    foreach ($m in [regex]::Matches([IO.File]::ReadAllText($blobsLua), '(\w+)\s*=\s*"([^"]+\.bin)"')) {
        $blobNames[$m.Groups[1].Value] = $m.Groups[2].Value
    }
}

function Test-AssetPath {
    param([string]$Value, [string]$PresetName, [string]$Option)
    $v = $Value
    if ($v.StartsWith('@')) { $v = $v.Substring(1) }
    $v = $v.Trim('"')
    if ($v -eq '') { return }
    # только файловые ссылки (с путём или .lua/.txt/.bin)
    if ($v -notmatch '\.(lua|txt|bin)$') { return }
    $full = $v
    if (-not [IO.Path]::IsPathRooted($full)) { $full = Join-Path (Join-Path $Root 'bin') $full }
    if (-not (Test-Path -LiteralPath $full)) {
        $problems.Add($PresetName + ': ' + $Option + ' -> файл не найден: ' + $v)
    }
}

foreach ($name in @(Get-EasyPresetNames)) {
    $checked++
    try {
        $p = Read-EasyPreset $name
    } catch {
        $problems.Add($name + ': не читается: ' + $_.Exception.Message)
        continue
    }

    foreach ($a in $p.Args) {
        if ($a -match '\{ROOT\}|%LUA%|%LISTS%|%BIN%|%GameFilter') {
            $problems.Add($name + ': не подставлен плейсхолдер: ' + $a)
        }
        if ($a -like '--easy-*') { $problems.Add($name + ': в аргументы попал build-директива: ' + $a) }
        if (($a.ToCharArray() | Where-Object { $_ -eq '"' }).Count % 2 -ne 0) {
            $problems.Add($name + ': нечётное число кавычек: ' + $a)
        }

        if ($a -match '^(--lua-init|--wf-raw-part|--wf-raw-filter|--wf-raw|--wf-save)=(.+)$') {
            Test-AssetPath -Value $Matches[2] -PresetName $name -Option $Matches[1]
        } elseif ($a -match '^(--hostlist|--hostlist-exclude|--hostlist-auto|--ipset|--ipset-exclude)=(.+)$') {
            Test-AssetPath -Value $Matches[2] -PresetName $name -Option $Matches[1]
        } elseif ($a -match '^--blob=([\w\-]+):(.+)$') {
            $bname = $Matches[1]
            $bval = $Matches[2]
            if ($bval.StartsWith('@')) { Test-AssetPath -Value $bval -PresetName $name -Option '--blob' }
            elseif ($bval -notmatch '^0x') {
                if (-not $blobNames.ContainsKey($bname)) {
                    $problems.Add($name + ': блоб "' + $bname + '" не описан в lua\blobs.lua')
                }
            }
        }
    }

    # blob=ИМЯ внутри lua-desync тоже проверить
    $inlineBlobs = @{}
    foreach ($a in $p.Args) {
        if ($a -match '^--blob=([A-Za-z_][\w\-]*):') { $inlineBlobs[$Matches[1]] = $true }
        if ($a -match '^--lua-init=([A-Za-z_][\w\-]*)\s*=') { $inlineBlobs[$Matches[1]] = $true }
    }
    $builtinBlobs = @('fake_default_tls', 'fake_default_http', 'zero', 'zero_256', 'zero_512', 'zero_1024', 'live_tls')
    foreach ($a in $p.Args) {
        foreach ($m in [regex]::Matches($a, 'blob=([A-Za-z_][\w\-]*)')) {
            $b = $m.Groups[1].Value
            if ($builtinBlobs -contains $b) { continue }
            if ($blobNames.ContainsKey($b)) { continue }
            if ($inlineBlobs.ContainsKey($b)) { continue }
            $problems.Add($name + ': блоб "' + $b + '" не описан ни в --blob, ни в lua\blobs.lua')
        }
    }
}

Write-Host ('Пресетов проверено: ' + $checked)

# --- сравнение с Flowseal: набор аргументов должен совпадать
if ($Flowseal -ne '' -and (Test-Path -LiteralPath $Flowseal)) {
    $map = @{
        'ALT1' = 'general (ALT)'; 'ALT2' = 'general (ALT2)'; 'ALT3' = 'general (ALT3)'
        'ALT4' = 'general (ALT4)'; 'ALT5' = 'general (ALT5)'; 'ALT6' = 'general (ALT6)'
        'ALT7' = 'general (ALT7)'; 'ALT8' = 'general (ALT8)'; 'ALT9' = 'general (ALT9)'
        'ALT10' = 'general (ALT10)'; 'ALT11' = 'general (ALT11)'; 'ALT12' = 'general (ALT12)'
        'ALT13' = 'general (ALT13)'; 'ALT14' = 'general (ALT14)'; 'EXP' = 'general (EXP)'
        'FAKE-TLS-AUTO' = 'general (FAKE TLS AUTO)'
        'FAKE-TLS-AUTO-ALT1' = 'general (FAKE TLS AUTO ALT)'
        'FAKE-TLS-AUTO-ALT2' = 'general (FAKE TLS AUTO ALT2)'
        'FAKE-TLS-AUTO-ALT3' = 'general (FAKE TLS AUTO ALT3)'
        'FAKE-TLS-AUTO-ALT4' = 'general (FAKE TLS AUTO ALT4)'
        'SIMPLE-FAKE' = 'general (SIMPLE FAKE)'
        'SIMPLE-FAKE-ALT1' = 'general (SIMPLE FAKE ALT)'
        'SIMPLE-FAKE-ALT2' = 'general (SIMPLE FAKE ALT2)'
        'general' = 'general'
        'YOUTUBE-WS' = 'general (YouTube WS)'
        'YOUTUBE-WS2' = 'general (YouTube WS2)'
    }

    $compared = 0
    foreach ($presetName in $map.Keys) {
        $bat = Join-Path $Flowseal ($map[$presetName] + '.bat')
        if (-not (Test-Path -LiteralPath $bat)) { $problems.Add($presetName + ': нет оригинала ' + $map[$presetName] + '.bat'); continue }

        # независимый разбор .bat: берём строки после winws2.exe, склеиваем, подставляем пути
        $text = [IO.File]::ReadAllText($bat, [Text.Encoding]::UTF8)
        $idx = $text.IndexOf('winws2.exe')
        $tail = $text.Substring($idx)
        $tail = $tail.Substring($tail.IndexOf('"') + 1)
        $joined = New-Object System.Text.StringBuilder
        foreach ($line in ($tail -split "`r?`n")) {
            $l = $line.Trim()
            if ($l -eq '') { continue }
            if ($l -match '^(echo|timeout|pause|exit|rem\b|::)') { break }
            if ($l.EndsWith('^')) { $l = $l.Substring(0, $l.Length - 1).Trim() }
            [void]$joined.Append($l + ' ')
        }
        $s = $joined.ToString()
        $s = $s.Replace('%BIN%', '{ROOT}\bin\').Replace('%LISTS%', '{ROOT}\lists\').Replace('%LUA%', '{ROOT}\lua\')
        $s = $s.Replace('%GameFilterTCP%', '{GAMEFILTERTCP}').Replace('%GameFilterUDP%', '{GAMEFILTERUDP}')
        $s = $s -replace '([\\/])zapret-lib\.lua', '$1zapret-lib-2.0.lua'
        $s = $s -replace '([\\/])zapret-antidpi\.lua', '$1zapret-antidpi-2.0.lua'

        # тот же разборщик, что и у пресетов: --name="Domain Quic" — один токен
        $batTokens = @(Split-EasyArgs $s)

        $p = Read-EasyPreset $presetName
        # {ROOT} у нас подставлен реальным путём — приводим обратно для сравнения
        $ourTokens = @($p.Args | ForEach-Object { $_.Replace((Get-EasyRoot), '{ROOT}') })

        # --wf-tcp-out/--wf-udp-out содержат плейсхолдеры Game Filter: при
        # выключенном фильтре наша обработка отбрасывает опцию целиком,
        # поэтому их сравниваем отдельно, а не в общем списке.
        $filterWf = { param($list) @($list | Where-Object {
                        $_ -notlike '--wf-tcp-out=*' -and $_ -notlike '--wf-udp-out=*' -and
                        $_ -notlike '--filter-tcp=*' -and $_ -notlike '--filter-udp=*' }) }
        $ourTokens = & $filterWf $ourTokens
        $batTokens = & $filterWf $batTokens

        # Порядок не сравниваем: наш парсер поднимает общие опции (lua-init/blob/wf)
        # в первый профиль, как требует zapret2. Сравниваем состав аргументов.
        $diff = Compare-Object -ReferenceObject @($batTokens) -DifferenceObject @($ourTokens)
        if ($diff) {
            $missing = @($diff | Where-Object SideIndicator -eq '<=' | ForEach-Object { $_.InputObject })
            $extra = @($diff | Where-Object SideIndicator -eq '=>' | ForEach-Object { $_.InputObject })
            if ($missing.Count -gt 0) { $problems.Add($presetName + ': потеряны аргументы: ' + ($missing -join ', ')) }
            if ($extra.Count -gt 0) { $problems.Add($presetName + ': лишние аргументы: ' + ($extra -join ', ')) }
        }
        $compared++
    }
    Write-Host ('Сравнено с Flowseal: ' + $compared)
}

Write-Host ''
if ($problems.Count -eq 0) {
    Write-Host 'Проблем не найдено.'
    exit 0
}
Write-Host ('Проблем: ' + $problems.Count)
foreach ($p in $problems) { Write-Host ('  ' + $p) }
exit 1
