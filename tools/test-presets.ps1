<#
  test-presets.ps1 — проверка пресетов «в бою»: HTTPS через каждый пресет.

  Как работает (по мотивам тестера Flowseal):
    1. останавливает службу (если запущена) и убирает лишние winws2;
    2. по очереди поднимает winws2 с аргументами пресета;
    3. для каждой цели делает HTTPS-запрос через curl и смотрит код ответа;
    4. гасит winws2, переходит к следующему пресету;
    5. в конце возвращает службу в прежнее состояние.

  Нужны права администратора: winws2 ставит драйвер WinDivert.

  Запуск:
    powershell -ExecutionPolicy Bypass -File tools\test-presets.ps1
    powershell ... -Presets AUTO,ALT1,ALT2
    powershell ... -Targets youtube,discord

  Вывод — строки вида:
    PRESET|ALT1|start
    RESULT|ALT1|youtube|200|1.42|ok
    PRESET|ALT1|done|3/3
#>

param(
    [string]$Root = '',
    [string[]]$Presets = @(),
    [string[]]$Targets = @('youtube', 'discord', 'google'),
    [int]$TimeoutSec = 8,
    [int]$WarmupMs = 2200
)

$ErrorActionPreference = 'Stop'
if (-not $Root) { $Root = Split-Path -Parent $PSScriptRoot }

. (Join-Path $Root 'core\Common.ps1')
. (Join-Path $Root 'core\Preset.ps1')
. (Join-Path $Root 'core\Service.ps1')

$targetUrls = @{
    youtube = 'https://www.youtube.com/'
    discord = 'https://discord.com/'
    google  = 'https://www.google.com/generate_204'
    telegram = 'https://web.telegram.org/'
    github  = 'https://github.com/'
}

function Write-TestLine { param([string]$Line) [Console]::Out.WriteLine($Line); [Console]::Out.Flush() }

if (-not (Test-EasyAdmin)) {
    Write-TestLine 'ERROR|нужны права администратора'
    exit 2
}

if (-not (Get-Command 'curl.exe' -ErrorAction SilentlyContinue)) {
    Write-TestLine 'ERROR|не найден curl.exe'
    exit 2
}

$winws = Get-Winws2Path
if (-not (Test-Path -LiteralPath $winws)) {
    Write-TestLine ('ERROR|не найден winws2: ' + $winws)
    exit 2
}

# --- прежнее состояние службы
$serviceWasRunning = ((Get-EasyServiceState) -eq 'Running')
if ($serviceWasRunning) {
    Write-TestLine 'INFO|останавливаю службу на время теста'
    try { [void](Stop-EasyService) } catch { Write-TestLine ('WARN|служба: ' + $_.Exception.Message) }
}
Start-Sleep -Milliseconds 400

# Служба остановлена выше; добиваем возможные осиротевшие winws2,
# иначе новый движок не сможет занять перехват.
$null = Stop-EasyWinws2
Start-Sleep -Milliseconds 300

if ($Presets.Count -eq 0) { $Presets = @(Get-EasyPresetNames) }
Write-TestLine ('INFO|пресетов к проверке: ' + $Presets.Count)

function Invoke-CurlTarget {
    param([string]$Url, [int]$Timeout)

    $args = @(
        '-s', '-o', 'NUL',
        '--max-time', [string]$Timeout,
        '--connect-timeout', [string][Math]::Min(6, $Timeout),
        '-k', '-w', '%{http_code} %{time_total}',
        $Url
    )
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $out = & curl.exe @args 2>$null
    $sw.Stop()
    $code = '000'
    $time = [math]::Round($sw.Elapsed.TotalSeconds, 2)
    if ($out) {
        $parts = ([string]$out).Trim() -split '\s+'
        if ($parts.Count -ge 1) { $code = $parts[0] }
        if ($parts.Count -ge 2) { $time = [double]::Parse($parts[1], [Globalization.CultureInfo]::InvariantCulture) }
    }
    $ok = $false
    $num = 0
    if ([int]::TryParse($code, [ref]$num)) { $ok = ($num -ge 200 -and $num -lt 400) }
    return [PSCustomObject]@{ Code = $code; Time = $time; Ok = $ok }
}

$results = New-Object System.Collections.Generic.List[object]

try {
    foreach ($name in $Presets) {
        Write-TestLine ('PRESET|' + $name + '|start')
        $okCount = 0
        $total = 0
        $proc = $null
        try {
            $preset = Read-EasyPreset $name
            $psi = New-Object System.Diagnostics.ProcessStartInfo
            $psi.FileName = $winws
            $psi.Arguments = ($preset.Args | ForEach-Object {
                if ($_ -match '\s') { '"' + $_ + '"' } else { $_ }
            }) -join ' '
            $psi.UseShellExecute = $false
            $psi.CreateNoWindow = $true
            $psi.RedirectStandardOutput = $true
            $psi.RedirectStandardError = $true
            $psi.WorkingDirectory = (Join-Path $Root 'bin')

            $proc = New-Object System.Diagnostics.Process
            $proc.StartInfo = $psi
            [void]$proc.Start()

            Start-Sleep -Milliseconds $WarmupMs
            if ($proc.HasExited) {
                Write-TestLine ('PRESET|' + $name + '|failed|движок завершился при старте')
                continue
            }

            foreach ($t in $Targets) {
                if (-not $targetUrls.ContainsKey($t)) { continue }
                $total++
                $r = Invoke-CurlTarget -Url $targetUrls[$t] -Timeout $TimeoutSec
                if ($r.Ok) { $okCount++ }
                $state = 'fail'
                if ($r.Ok) { $state = 'ok' }
                Write-TestLine ('RESULT|' + $name + '|' + $t + '|' + $r.Code + '|' + $r.Time + '|' + $state)
                $results.Add([PSCustomObject]@{ Preset = $name; Target = $t; Code = $r.Code; Time = $r.Time; Ok = $r.Ok })
            }
            Write-TestLine ('PRESET|' + $name + '|done|' + $okCount + '/' + $total)
        } catch {
            Write-TestLine ('PRESET|' + $name + '|error|' + $_.Exception.Message)
        } finally {
            if ($proc -and -not $proc.HasExited) {
                try { $proc.Kill(); $proc.WaitForExit(3000) } catch { }
            }
            Start-Sleep -Milliseconds 350
        }
    }
} finally {
    if ($serviceWasRunning) {
        Write-TestLine 'INFO|возвращаю службу'
        try {
            $saved = Get-EasySettings
            $savedPreset = [string]$saved['Preset']
            if ($savedPreset -eq '') { $savedPreset = 'AUTO' }
            [void](Install-EasyService -Preset $savedPreset)
        } catch { Write-TestLine ('WARN|служба: ' + $_.Exception.Message) }
    }
}

# --- сводка
$byPreset = $results | Group-Object Preset
Write-TestLine 'SUMMARY|start'
foreach ($g in ($byPreset | Sort-Object Name)) {
    $ok = @($g.Group | Where-Object { $_.Ok }).Count
    $avg = 0
    if ($g.Count -gt 0) { $avg = [math]::Round((($g.Group | Measure-Object -Property Time -Average).Average), 2) }
    Write-TestLine ('SUMMARY|' + $g.Name + '|' + $ok + '|' + $g.Count + '|' + $avg)
}
Write-TestLine 'DONE'
