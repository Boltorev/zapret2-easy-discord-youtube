<#
  Update.ps1 — проверка новой версии сборки Zapret2 Easy на GitHub.
  Ничего не скачивает и не устанавливает: только сообщает и даёт ссылку.

  Репозиторий: https://github.com/Boltorev/zapret2-easy-discord-youtube
  Никакой телеметрии: это одно сетевое обращение, кроме обновления списков.
#>

# Ссылка на наш репозиторий с релизами
$script:EasyReleasesUrl  = 'https://github.com/Boltorev/zapret2-easy-discord-youtube/releases'
$script:EasyReleasesApi  = 'https://api.github.com/repos/Boltorev/zapret2-easy-discord-youtube/releases/latest'
$script:EasyReleasesPage = 'https://github.com/Boltorev/zapret2-easy-discord-youtube/releases/latest'

function Get-EasyVersionInfo {
    $file = Join-Path (Get-EasyRoot) 'VERSION'
    $info = @{ easy = 'неизвестно'; engine = 'неизвестно' }
    if (Test-Path -LiteralPath $file) {
        foreach ($line in (Get-Content -LiteralPath $file -Encoding UTF8)) {
            if ($line -match '^\s*easy\s*=\s*(\S+)')   { $info['easy'] = $Matches[1] }
            if ($line -match '^\s*engine\s*=\s*(\S+)') { $info['engine'] = $Matches[1] }
        }
    }
    return $info
}

function Get-EasyReleasesPage { return $script:EasyReleasesPage }

<# Сравнение версий вида 1.2.0 / 1.10.3: возвращает 1, 0 или -1. #>
function Compare-EasyVersion {
    param([string]$A, [string]$B)

    $norm = { param($v) ($v.Trim().TrimStart('v', 'V') -split '[.\-+]') | Where-Object { $_ -ne '' } }
    $pa = @(& $norm $A)
    $pb = @(& $norm $B)
    $n = [Math]::Max($pa.Count, $pb.Count)
    for ($i = 0; $i -lt $n; $i++) {
        $x = 0; $y = 0
        if ($i -lt $pa.Count) { [void][int]::TryParse([string]$pa[$i], [ref]$x) }
        if ($i -lt $pb.Count) { [void][int]::TryParse([string]$pb[$i], [ref]$y) }
        if ($x -gt $y) { return 1 }
        if ($x -lt $y) { return -1 }
    }
    return 0
}

<#
  Проверяет последний релиз в нашем репозитории.
  Возвращает объект: Ok, Current, Latest, HasUpdate, Url, Error.
  Ошибка сети — не ошибка сборки: просто Ok = $false.
#>
function Test-EasyUpdate {
    $v = Get-EasyVersionInfo
    $result = [PSCustomObject]@{
        Ok        = $false
        Current   = [string]$v['easy']
        Latest    = ''
        HasUpdate = $false
        Url       = $script:EasyReleasesPage
        Error     = ''
    }

    try {
        $headers = @{ 'User-Agent' = 'Zapret2-Easy'; 'Accept' = 'application/vnd.github+json' }
        $resp = Invoke-WebRequest -Uri $script:EasyReleasesApi -UseBasicParsing -Headers $headers -TimeoutSec 12 -ErrorAction Stop
        $j = $resp.Content | ConvertFrom-Json
        $tag = [string]$j.tag_name
        if (-not [string]::IsNullOrWhiteSpace($tag)) {
            $result.Latest = $tag.TrimStart('v', 'V')
            if (-not [string]::IsNullOrWhiteSpace([string]$j.html_url)) { $result.Url = [string]$j.html_url }
            $result.HasUpdate = ((Compare-EasyVersion $result.Latest $result.Current) -gt 0)
        }
        $result.Ok = $true
    } catch {
        $result.Error = $_.Exception.Message
    }
    return $result
}

<# Консольная проверка (пункт меню). #>
function Invoke-EasyUpdateCheck {
    Write-EasyBanner 'ПРОВЕРКА ОБНОВЛЕНИЙ'

    $v = Get-EasyVersionInfo
    Write-EasyLog ('Установлено: Zapret2 Easy v' + $v['easy'] + ', движок zapret2 ' + $v['engine']) 'INFO'

    $r = Test-EasyUpdate
    if (-not $r.Ok) {
        Write-EasyLog ('Не удалось проверить обновления: ' + $r.Error) 'ERR'
        Write-EasyLog 'Это не ошибка сборки: проверьте интернет и повторите позже.' 'INFO'
        return $r
    }

    Write-EasyLog ('Последний релиз: v' + $r.Latest) 'INFO'
    if ($r.HasUpdate) {
        Write-EasyLog ('Доступно обновление: v' + $r.Latest) 'OK'
        Write-EasyLog ('Скачать: ' + $r.Url) 'INFO'
    } else {
        Write-EasyLog 'У вас последняя версия.' 'OK'
    }
    Write-EasyLog 'Все релизы: ' + $script:EasyReleasesUrl 'INFO'
    return $r
}
