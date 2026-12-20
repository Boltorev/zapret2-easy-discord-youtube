<#
  Service.ps1 - установка, удаление и статус службы Windows Zapret2 Easy.
  Dot-source:  . "$PSScriptRoot\Common.ps1"; . "$PSScriptRoot\Preset.ps1"; . "$PSScriptRoot\Service.ps1"

  Имя службы: zapret2easy (не конфликтует с zapret/WinDivert от других сборок).
  Служба привязывается к тому пути, из которого её установили: путь может быть
  любым, включая папки с пробелами и кириллицей.
#>

$script:EasyServiceName        = 'zapret2easy'
$script:EasyServiceDisplayName = 'Zapret2 Easy DPI bypass'
$script:EasyServiceDescription = 'Zapret2 Easy - DPI bypass for Windows. Independent build, not affiliated with bol-van or Flowseal.'

function Get-EasyServiceName { return $script:EasyServiceName }

<# Обёртка над sc.exe с полным контролем строки аргументов. #>
function Invoke-ScExe {
    param([Parameter(Mandatory = $true)][string]$Arguments)

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName               = Join-Path $env:SystemRoot 'System32\sc.exe'
    $psi.Arguments              = $Arguments
    $psi.UseShellExecute        = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError  = $true
    $psi.CreateNoWindow         = $true

    $proc = New-Object System.Diagnostics.Process
    $proc.StartInfo = $psi
    [void]$proc.Start()
    $out = $proc.StandardOutput.ReadToEnd()
    $err = $proc.StandardError.ReadToEnd()
    [void]$proc.WaitForExit(30000)
    $code = -1
    try { $code = $proc.ExitCode } catch { }
    return [PSCustomObject]@{ Code = $code; Out = $out; Err = $err }
}

<#
  Строка запуска службы: путь к winws2.exe в кавычках + аргументы.
  Аргументы с пробелами тоже в кавычках (пути к lists/lua/fake).

  Почему это отдельная функция: раньше binPath собирался как
  '"' + exe + '"' + аргументы, а потом целиком ещё раз оборачивался в кавычки.
  Пока папка была без пробелов, sc.exe это проглатывал.
  Если в пути есть пробел — «Мой запрет», «Desktop\Test Zapret», имя
  пользователя с пробелом, OneDrive — sc.exe возвращал код 1639
  («недопустимые параметры командной строки») и служба не создавалась.
#>
function ConvertTo-EasyServiceBinPath {
    param([Parameter(Mandatory = $true)][string[]]$Arguments)

    $exe = Get-Winws2Path
    $q = [char]34
    $parts = New-Object System.Collections.Generic.List[string]
    $parts.Add($q + $exe + $q)
    foreach ($a in $Arguments) {
        if ($a -match '\s') { $parts.Add($q + $a + $q) } else { $parts.Add($a) }
    }
    return ($parts -join ' ')
}

<# Состояние службы: NotInstalled / Stopped / Running / Unknown #>
function Get-EasyServiceState {
    $r = Invoke-ScExe ("query " + $script:EasyServiceName)
    if ($r.Out -match '1060' -or $r.Err -match '1060') { return 'NotInstalled' }
    if ($r.Code -eq 0) {
        if ($r.Out -match 'RUNNING') { return 'Running' }
        if ($r.Out -match 'STOPPED' -or $r.Out -match 'STOP_PENDING') { return 'Stopped' }
    }
    # sc не дал ответа (локализация, длинный путь, ошибка) — спрашиваем WMI
    try {
        $obj = Get-CimInstance Win32_Service -Filter ("Name='" + $script:EasyServiceName + "'") -ErrorAction Stop
        if (-not $obj) { return 'NotInstalled' }
        switch ([string]$obj.State) {
            'Running'      { return 'Running' }
            'Stopped'      { return 'Stopped' }
            'Start Pending' { return 'Stopped' }
            'Stop Pending'  { return 'Stopped' }
        }
        return 'Unknown'
    } catch { }
    return 'Unknown'
}

<# Текст состояния для меню. #>
function Get-EasyServiceStateText {
    switch (Get-EasyServiceState) {
        'NotInstalled' { return 'не установлена' }
        'Running'      { return 'установлена, РАБОТАЕТ' }
        'Stopped'      { return 'установлена, ОСТАНОВЛЕНА' }
        default        { return 'состояние неизвестно' }
    }
}

<#
  Путь из binPath службы — чтобы поймать перенос папки.

  Источники по порядку:
    1) реестр HKLM\SYSTEM\CurrentControlSet\Services\<имя>\ImagePath — работает
       всегда, в том числе для длинных строк и локализованной Windows;
    2) sc qc — на русской Windows имя поля другое, к тому же для очень длинного
       binPath (наш случай: ~5 КБ аргументов) sc возвращает 1734 «array bounds
       are invalid», поэтому это только запасной вариант;
    3) WMI Win32_Service.PathName.
#>
function Get-EasyServiceBinaryPath {
    $svc = $script:EasyServiceName

    try {
        $key = 'HKLM:\SYSTEM\CurrentControlSet\Services\' + $svc
        $val = (Get-ItemProperty -LiteralPath $key -Name 'ImagePath' -ErrorAction Stop).ImagePath
        if ($val) { return ([string]$val).Trim() }
    } catch { }

    $r = Invoke-ScExe ("qc " + $svc)
    if ($r.Code -eq 0) {
        foreach ($line in ($r.Out -split "`r?`n")) {
            if ($line -match 'winws2\.exe') {
                $idx = $line.IndexOf(':')
                if ($idx -ge 0) { return $line.Substring($idx + 1).Trim() }
            }
        }
    }

    try {
        $obj = Get-CimInstance Win32_Service -Filter ("Name='" + $svc + "'") -ErrorAction Stop
        if ($obj -and $obj.PathName) { return ([string]$obj.PathName).Trim() }
    } catch { }
    return $null
}

<# Путь к exe из строки binPath (с кавычками или без). #>
function Get-EasyExeFromBinaryPath {
    param([string]$BinaryPath)
    if (-not $BinaryPath) { return '' }
    $bp = $BinaryPath.Trim()
    if ($bp.StartsWith('"')) {
        $end = $bp.IndexOf('"', 1)
        if ($end -gt 1) { return $bp.Substring(1, $end - 1) }
    }
    $sp = $bp.IndexOf(' ')
    if ($sp -gt 0) { return $bp.Substring(0, $sp) }
    return $bp
}

<# Служба есть, но её exe по указанному пути отсутствует (папку перенесли/удалили). #>
function Test-EasyServiceImageMissing {
    $bp = Get-EasyServiceBinaryPath
    if (-not $bp) { return $false }
    $exe = Get-EasyExeFromBinaryPath $bp
    if ($exe -eq '') { return $false }
    return (-not (Test-Path -LiteralPath $exe))
}

<# Установка службы с указанным пресетом. #>
function Install-EasyService {
    param([Parameter(Mandatory = $true)][string]$Preset)

    Assert-EasyAdmin

    $issues = @(Test-EasyPath)
    foreach ($i in $issues) { Write-EasyLog "Путь: $i" 'WARN' }

    $missing = @(Test-EasyRuntime)
    if ($missing.Count -gt 0) { throw ("Не хватает файлов движка: " + ($missing -join ', ')) }

    $p = Read-EasyPreset $Preset
    $exe = Get-Winws2Path
    $svc = $script:EasyServiceName
    $q = [char]34

    # Строка запуска: путь к exe и аргументы с пробелами — каждый в кавычках.
    # Внутрь sc.exe строка уходит ОДИН раз и без внешних кавычек: повторное
    # оборачивание ломало create при пробелах в пути (код 1639).
    $binPath = ConvertTo-EasyServiceBinPath -Arguments $p.Args

    $state = Get-EasyServiceState
    if ($state -ne 'NotInstalled') {
        Write-EasyLog "Служба $svc уже существует — переустанавливаю." 'WARN'
        [void](Invoke-ScExe ("stop " + $svc))
        for ($i = 0; $i -lt 20; $i++) {
            Start-Sleep -Milliseconds 300
            if ((Get-EasyServiceState) -ne 'Running') { break }
        }
        [void](Stop-EasyWinws2)
        [void](Invoke-ScExe ("delete " + $svc))
        for ($i = 0; $i -lt 20; $i++) {
            Start-Sleep -Milliseconds 300
            if ((Get-EasyServiceState) -eq 'NotInstalled') { break }
        }
    }

    Write-EasyLog ("Устанавливаю службу $svc с пресетом '$Preset'") 'INFO'
    $created = $false
    $createError = ''

    # Основной путь: sc.exe с экранированными кавычками (\" внутри значения).
    # New-Service в PowerShell 5.1 снимает внутренние кавычки у аргументов:
    # при пути с пробелами ("Windows - GUI") аргументы вида
    # `--blob=...@C:\...\Windows - GUI\fake\x.bin` превращаются в мусор,
    # и winws2 падает сразу после старта службы (1067). Поэтому создаём
    # службу через sc.exe и затем проверяем сохранённую строку запуска.
    $escaped = $binPath.Replace([string]$q, '\' + $q)
    $createArgs = 'create ' + $svc + ' binPath= ' + $q + $escaped + $q +
                  ' DisplayName= ' + $q + $script:EasyServiceDisplayName + $q +
                  ' start= auto'
    $r = Invoke-ScExe $createArgs
    if ($r.Code -eq 0) {
        $created = $true
        Write-EasyLog 'Служба создана (sc.exe).' 'DBG'
    } else {
        $createError = ($r.Out + ' ' + $r.Err).Trim()
        Write-EasyLog ("sc.exe create не сработал: " + $createError + ". Пробую New-Service.") 'WARN'
        try {
            New-Service -Name $svc -BinaryPathName $binPath `
                -DisplayName $script:EasyServiceDisplayName -StartupType Automatic -ErrorAction Stop | Out-Null
            $created = $true
            Write-EasyLog 'Служба создана (New-Service).' 'DBG'
        } catch {
            $msg = $_.Exception.Message
            $hint = ''
            if ($r.Code -eq 1639) {
                $hint = " Код 1639 — не разобрана строка запуска. Путь сборки: $($binPath)"
            }
            throw ("Не удалось создать службу (sc.exe, код " + $r.Code + "): " + $createError + $hint + "; New-Service: " + $msg)
        }
    }

    [void](Invoke-ScExe ('description ' + $svc + ' ' + $q + $script:EasyServiceDescription + $q))

    # Проверяем, что Windows сохранила именно наш путь и кавычки аргументов
    # (а не обрезала по пробелу). Если SCM/New-Service переписал строку —
    # синхронизируем ImagePath в реестре: служба ещё не запущена, это безопасно.
    $savedPath = Get-EasyServiceBinaryPath
    if ($savedPath -and $savedPath -ne $binPath) {
        Write-EasyLog 'Строка запуска службы отличается от ожидаемой — исправляю ImagePath в реестре.' 'WARN'
        try {
            $svcKey = 'HKLM:\SYSTEM\CurrentControlSet\Services\' + $svc
            Set-ItemProperty -LiteralPath $svcKey -Name 'ImagePath' -Value $binPath -Type ExpandString -ErrorAction Stop
            $savedPath = Get-EasyServiceBinaryPath
        } catch {
            Write-EasyLog ('Не удалось исправить ImagePath: ' + $_.Exception.Message) 'ERR'
        }
    }
    if (-not $savedPath -or $savedPath -notlike ('*' + $exe + '*')) {
        Write-EasyLog ('ВНИМАНИЕ: в службе сохранён другой путь: ' + $savedPath) 'ERR'
    } elseif ($savedPath -ne $binPath) {
        Write-EasyLog ('ВНИМАНИЕ: строка запуска службы всё ещё отличается. Сохранено: ' + $savedPath) 'ERR'
    }

    # запоминаем пресет, чтобы показывать в статусе
    $s = Get-EasySettings
    $s['Preset'] = $Preset
    Save-EasySettings $s

    Write-EasyLog 'Запускаю службу...' 'INFO'
    $st = Invoke-ScExe ("start " + $svc)
    Start-Sleep -Milliseconds 2000

    $state = Get-EasyServiceState
    if ($state -eq 'Running') {
        Write-EasyLog ("Служба установлена и работает. Пресет: $Preset") 'OK'
        return $true
    }

    Write-EasyLog ("Служба создана, но не запустилась (состояние: $state).") 'ERR'
    if ($st.Out -match '1053|1054|1066|1058') {
        Write-EasyLog 'Код 1053/1054/1066 — движок не удержался в службе. Смотрите logs\winws2-*.log' 'ERR'
    }
    Write-EasyLog ('Вывод sc: ' + ($st.Out + ' ' + $st.Err).Trim()) 'ERR'
    return $false
}

<# Остановка службы без удаления (служба остаётся установленной). #>
function Stop-EasyService {
    Assert-EasyAdmin
    $svc = $script:EasyServiceName
    $state = Get-EasyServiceState
    if ($state -eq 'NotInstalled') {
        Write-EasyLog "Служба $svc не установлена — останавливать нечего." 'INFO'
        return $false
    }
    if ($state -ne 'Running') {
        Write-EasyLog "Служба $svc уже остановлена." 'INFO'
        return $true
    }

    Write-EasyLog "Останавливаю службу $svc" 'INFO'
    [void](Invoke-ScExe ("stop " + $svc))
    for ($i = 0; $i -lt 20; $i++) {
        Start-Sleep -Milliseconds 500
        if ((Get-EasyServiceState) -ne 'Running') { break }
    }
    # процесс мог пережить остановку службы
    [void](Stop-EasyWinws2)

    if ((Get-EasyServiceState) -eq 'Running') {
        Write-EasyLog 'Служба всё ещё в состоянии RUNNING.' 'ERR'
        return $false
    }
    Write-EasyLog 'Служба остановлена.' 'OK'
    return $true
}

<# Удаление службы. Драйвер WinDivert — по флагу (он разделяемый с другими инструментами). #>
function Remove-EasyService {
    param([switch]$WithDriver)

    Assert-EasyAdmin
    $svc = $script:EasyServiceName

    $state = Get-EasyServiceState
    if ($state -eq 'NotInstalled') {
        Write-EasyLog "Служба $svc не установлена." 'INFO'
    } else {
        Write-EasyLog "Останавливаю службу $svc" 'INFO'
        [void](Invoke-ScExe ("stop " + $svc))
        for ($i = 0; $i -lt 20; $i++) {
            Start-Sleep -Milliseconds 500
            if ((Get-EasyServiceState) -ne 'Running') { break }
        }
        [void](Stop-EasyWinws2)
        Write-EasyLog "Удаляю службу $svc" 'INFO'
        $r = Invoke-ScExe ("delete " + $svc)
        if ($r.Code -ne 0 -and $r.Out -notmatch '1060') {
            Write-EasyLog ("sc delete: " + ($r.Out + ' ' + $r.Err).Trim()) 'WARN'
        }
        Start-Sleep -Milliseconds 800
        if ((Get-EasyServiceState) -eq 'NotInstalled') {
            Write-EasyLog 'Служба удалена.' 'OK'
        } else {
            Write-EasyLog 'Служба всё ещё видна в системе — возможно, требуется перезагрузка.' 'WARN'
        }
    }

    # Служба удалена. Процесс, который она породила, мог пережить удаление —
    # добиваем и ПРОВЕРЯЕМ, иначе удаление не считается завершённым.
    $kill = Stop-EasyWinws2
    if (-not $kill.Gone) {
        Write-EasyLog 'Удаление НЕ завершено: процесс winws2 не завершился.' 'ERR'
        Write-EasyLog 'Завершите его вручную (Диспетчер задач -> winws2) и повторите удаление.' 'ERR'
        return $false
    }
    Write-EasyLog 'Процесс winws2 завершён, проверено.' 'OK'

    if ($WithDriver) {
        $d = Invoke-ScExe 'query WinDivert'
        if ($d.Code -eq 0) {
            Write-EasyLog 'Останавливаю и удаляю драйвер WinDivert (разделяемый с другими инструментами).' 'WARN'
            [void](Invoke-ScExe 'stop WinDivert')
            Start-Sleep -Milliseconds 800
            [void](Invoke-ScExe 'delete WinDivert')
            Write-EasyLog 'Драйвер WinDivert удалён.' 'OK'
        } else {
            Write-EasyLog 'Драйвер WinDivert не зарегистрирован — чистить нечего.' 'INFO'
        }
    } else {
        $d = Invoke-ScExe 'query WinDivert'
        if ($d.Code -eq 0) {
            Write-EasyLog 'Драйвер WinDivert оставлен (он разделяемый). Убрать: пункт удаления с очисткой драйвера.' 'INFO'
        }
    }

    return $true
}

<# Подробный статус для меню. #>
function Show-EasyServiceStatus {
    $svc = $script:EasyServiceName
    Write-EasyLog ("Путь сборки : " + (Get-EasyRoot)) 'INFO'
    Write-EasyLog ("Состояние   : " + (Get-EasyServiceStateText)) 'INFO'

    $bp = Get-EasyServiceBinaryPath
    if ($bp) {
        Write-EasyLog ("binPath     : " + $bp) 'INFO'
        $exe = Get-Winws2Path
        if ($bp -notlike ("*" + $exe + "*")) {
            Write-EasyLog 'ВНИМАНИЕ: путь в службе НЕ совпадает с текущей папкой сборки.' 'ERR'
            Write-EasyLog 'Папку переносили? Переустановите службу (пункт меню «Установить»).' 'ERR'
        }
    }

    $s = Get-EasySettings
    Write-EasyLog ("Пресет      : " + $s['Preset']) 'INFO'
    Write-EasyLog ("IPSet Filter: " + $(if ($s['IPSetFilter']) { 'включён' } else { 'выключен' })) 'INFO'
    Write-EasyLog ("Game Filter : " + $(if ($s['GameFilter']) { 'включён' } else { 'выключен' })) 'INFO'

    $state = Get-EasyServiceState
    $procs = @(Get-EasyWinws2Process)
    if ($state -eq 'Running' -and $procs.Count -gt 0) {
        Write-EasyLog ("Процессы    : " + (($procs | ForEach-Object { "winws2#$($_.Id)" }) -join ', ')) 'OK'
    } elseif ($state -eq 'Running' -and $procs.Count -eq 0) {
        Write-EasyLog 'Процессы    : служба RUNNING, но процесса winws2 НЕТ — служба не работает.' 'ERR'
    } elseif ($procs.Count -gt 0) {
        Write-EasyLog ("Процессы    : ОСИРОТЕВШИЙ winws2 (" + (($procs | ForEach-Object { "#$($_.Id)" }) -join ', ') + "), службы нет.") 'WARN'
        Write-EasyLog '              Процесс не связан со службой. Убрать: Диагностика -> «убить осиротевшие winws2».' 'WARN'
    } else {
        Write-EasyLog 'Процессы    : наших winws2 не запущено (согласовано с состоянием службы)' 'OK'
    }

    $drv = Invoke-ScExe 'query WinDivert'
    if ($drv.Code -eq 0) {
        if ($drv.Out -match 'RUNNING') { Write-EasyLog 'Драйвер     : WinDivert RUNNING' 'INFO' }
        else { Write-EasyLog 'Драйвер     : WinDivert зарегистрирован, не запущен' 'INFO' }
    } else {
        Write-EasyLog 'Драйвер     : WinDivert не зарегистрирован' 'INFO'
    }
}

<#
  Осиротевшие winws2: наш процесс есть, но служба не в состоянии Running.
  Такие процессы не связаны с менеджером служб и должны быть убраны.
#>
function Find-EasyOrphanWinws2 {
    $state = Get-EasyServiceState
    if ($state -eq 'Running') { return @() }
    return @(Get-EasyWinws2Process)
}

<# Убивает осиротевшие процессы. Возвращает объект Stop-EasyWinws2 или $null, если их не было. #>
function Remove-EasyOrphanWinws2 {
    $orphans = @(Find-EasyOrphanWinws2)
    if ($orphans.Count -eq 0) {
        Write-EasyLog 'Осиротевших winws2 не найдено.' 'OK'
        return $null
    }
    Write-EasyLog ("Найдено осиротевших winws2: " + (($orphans | ForEach-Object { "#$($_.Id)" }) -join ', ')) 'WARN'
    $r = Stop-EasyWinws2
    if ($r.Gone) { Write-EasyLog 'Осиротевшие процессы убраны, проверено.' 'OK' }
    else { Write-EasyLog 'Часть процессов не удалось убрать.' 'ERR' }
    return $r
}