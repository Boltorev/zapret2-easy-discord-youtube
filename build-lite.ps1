<#
  build-lite.ps1 — собирает тонкий лаунчер Zapret2 Easy.

  Он ничего не распаковывает и не трогает службы: только запускает
  core\Gui.ps1 из своей папки. Тяжёлый самособирающийся EXE больше не нужен —
  именно его поведение (распаковка в AppData + работа со службой) вызывало
  ложные срабатывания антивирусов.

  Запуск:  powershell -ExecutionPolicy Bypass -File build-lite.ps1
#>

$ErrorActionPreference = 'Stop'

$root     = $PSScriptRoot
$src      = Join-Path $root 'launcher-lite\LauncherLite.cs'
$manifest = Join-Path $root 'launcher\app.manifest'
$iconPath = Join-Path $root 'app.ico'
$outPath  = Join-Path $root 'zapret2-easy-lite.exe'

$csc = Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (-not (Test-Path -LiteralPath $csc)) {
    $csc = Join-Path $env:SystemRoot 'Microsoft.NET\Framework\v4.0.30319\csc.exe'
}
if (-not (Test-Path -LiteralPath $csc)) { throw 'Не найден csc.exe (.NET Framework 4.x).' }

$cscArgs = @(
    '/nologo',
    '/target:winexe',
    '/platform:anycpu',
    '/optimize+',
    "/out:$outPath",
    "/win32manifest:$manifest",
    "/win32icon:$iconPath",
    '/r:System.dll',
    '/r:System.Drawing.dll',
    '/r:System.Windows.Forms.dll',
    $src
)

Push-Location $root
try {
    & $csc @cscArgs
    $code = $LASTEXITCODE
} finally {
    Pop-Location
}
if ($code -ne 0) { throw ('csc.exe вернул код ' + $code) }

$item = Get-Item -LiteralPath $outPath
Write-Host ('Готово: ' + $item.FullName + '  (' + [math]::Round($item.Length / 1KB, 1) + ' КБ)')
