<#
  build-exe.ps1 — собирает Zapret2 Easy в один EXE.

  Что делает:
    1. рисует иконку (та же, что у мобильной версии: щит с молнией);
    2. упаковывает рабочую часть (bin, core, fake, lists, lua, presets, документы)
       в payload.zip;
    3. компилирует zapret2-easy.exe с встроенным payload и манифестом
       «требуются права администратора».

  Нужен только при разработке: пользователю уходит готовый EXE.
  csc.exe берётся из .NET Framework 4.x (есть в Windows 10/11).

  Запуск:  powershell -ExecutionPolicy Bypass -File build-exe.ps1
#>

$ErrorActionPreference = 'Stop'

$root     = $PSScriptRoot
$src      = Join-Path $root 'launcher\Launcher.cs'
$manifest = Join-Path $root 'launcher\app.manifest'
$iconPath = Join-Path $root 'app.ico'
$outPath  = Join-Path $root 'zapret2-easy.exe'

# ---------------------------------------------------------------------------
#  Иконка: тёмно-зелёный фон, белый щит и молния — как в приложении на Android
# ---------------------------------------------------------------------------
Add-Type -AssemblyName System.Drawing

function New-ShieldBitmap {
    param([int]$Size = 256)

    $bmp = New-Object System.Drawing.Bitmap($Size, $Size)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'
    $g.Clear([System.Drawing.Color]::Transparent)

    $bg = [System.Drawing.ColorTranslator]::FromHtml('#0B3D2E')
    $fg = [System.Drawing.Color]::White

    # фон: скруглённый квадрат
    $radius = [single]($Size * 0.22)
    $d = $radius * 2
    $bgPath = New-Object System.Drawing.Drawing2D.GraphicsPath
    $bgPath.AddArc(0, 0, $d, $d, 180, 90)
    $bgPath.AddArc(($Size - $d), 0, $d, $d, 270, 90)
    $bgPath.AddArc(($Size - $d), ($Size - $d), $d, $d, 0, 90)
    $bgPath.AddArc(0, ($Size - $d), $d, $d, 90, 90)
    $bgPath.CloseFigure()
    $bgBrush = New-Object System.Drawing.SolidBrush($bg)
    $g.FillPath($bgBrush, $bgPath)
    $bgBrush.Dispose()
    $bgPath.Dispose()

    # координаты взяты из Android-вектора, viewport 108x108
    $k = [single]($Size / 108.0)
    $P = { param([single]$x, [single]$y) New-Object System.Drawing.PointF(($x * $k), ($y * $k)) }

    # щит
    $shield = New-Object System.Drawing.Drawing2D.GraphicsPath
    $shield.AddLine((& $P 54 18), (& $P 82 29))
    $shield.AddLine((& $P 82 29), (& $P 82 52))
    $shield.AddBezier((& $P 82 52), (& $P 82 69), (& $P 70 82), (& $P 54 89))
    $shield.AddBezier((& $P 54 89), (& $P 38 82), (& $P 26 69), (& $P 26 52))
    $shield.AddLine((& $P 26 52), (& $P 26 29))
    $shield.CloseFigure()
    $white = New-Object System.Drawing.SolidBrush($fg)
    $g.FillPath($white, $shield)
    $white.Dispose()
    $shield.Dispose()

    # молния
    $bolt = New-Object System.Drawing.Drawing2D.GraphicsPath
    $bolt.AddPolygon(@(
        (& $P 58 30), (& $P 42 58), (& $P 52 58),
        (& $P 49 78), (& $P 68 48), (& $P 57 48)
    ))
    $boltBrush = New-Object System.Drawing.SolidBrush($bg)
    $g.FillPath($boltBrush, $bolt)
    $boltBrush.Dispose()
    $bolt.Dispose()

    $g.Dispose()
    return $bmp
}

<# Сохраняет иконку в формате ICO (одна запись 256x256, PNG внутри). #>
function Save-ShieldIcon {
    param([string]$IconFile, [int]$Size = 256)

    $bmp = New-ShieldBitmap -Size $Size
    $pngStream = New-Object System.IO.MemoryStream
    $bmp.Save($pngStream, [System.Drawing.Imaging.ImageFormat]::Png)
    $png = $pngStream.ToArray()
    $pngStream.Dispose()
    $bmp.Dispose()

    $fs = [System.IO.File]::Open($IconFile, [System.IO.FileMode]::Create)
    try {
        $bw = New-Object System.IO.BinaryWriter($fs)
        $bw.Write([UInt16]0)
        $bw.Write([UInt16]1)
        $bw.Write([UInt16]1)
        $bw.Write([Byte]0)
        $bw.Write([Byte]0)
        $bw.Write([Byte]0)
        $bw.Write([Byte]0)
        $bw.Write([UInt16]1)
        $bw.Write([UInt16]32)
        $bw.Write([UInt32]$png.Length)
        $bw.Write([UInt32]22)
        $bw.Write($png)
        $bw.Flush()
    } finally {
        $fs.Dispose()
    }
}

Save-ShieldIcon -IconFile $iconPath -Size 256
Write-Host ('Иконка: ' + $iconPath)

# ---------------------------------------------------------------------------
#  Payload: рабочая часть в один zip (распакуется в %LOCALAPPDATA%\Zapret2Easy\app)
# ---------------------------------------------------------------------------
$payloadPath = Join-Path $root 'payload.zip'
$versionPath = Join-Path $root 'payload.version'
if (Test-Path -LiteralPath $payloadPath) { Remove-Item -LiteralPath $payloadPath -Force }

$payloadItems = @(
    'bin', 'core', 'fake', 'lists', 'lua', 'presets', 'tools',
    'VERSION', 'README.md', 'CHANGELOG.md', 'LICENSE',
    'PRESETS.md', 'THIRD_PARTY_NOTICES.md', 'app.ico'
)
$payloadRoot = Join-Path $env:TEMP ('zapret-payload-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $payloadRoot -Force | Out-Null
try {
    foreach ($item in $payloadItems) {
        $srcItem = Join-Path $root $item
        if (-not (Test-Path -LiteralPath $srcItem)) { Write-Host ('  пропуск (нет файла): ' + $item); continue }
        Copy-Item -LiteralPath $srcItem -Destination $payloadRoot -Recurse -Force
    }
    $junk = @('logs', 'easy.settings.json', 'launcher', 'zapret2-easy.exe',
              'build-exe.ps1', 'payload.zip', 'payload.version', 'SHA256SUMS.txt',
              '.version', 'service.bat')
    foreach ($j in $junk) {
        $p = Join-Path $payloadRoot $j
        if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Recurse -Force }
    }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::CreateFromDirectory(
        $payloadRoot, $payloadPath,
        [System.IO.Compression.CompressionLevel]::Optimal, $false)
} finally {
    Remove-Item -LiteralPath $payloadRoot -Recurse -Force -ErrorAction SilentlyContinue
}

$easyVersion = '0.0.0'
$versionFile = Join-Path $root 'VERSION'
if (Test-Path -LiteralPath $versionFile) {
    foreach ($line in Get-Content -LiteralPath $versionFile -Encoding UTF8) {
        if ($line -match '^\s*easy\s*=\s*(.+)$') { $easyVersion = $Matches[1].Trim() }
    }
}
[IO.File]::WriteAllText($versionPath, $easyVersion + "`n", (New-Object System.Text.UTF8Encoding($false)))
$stampPath = Join-Path $root 'payload.stamp'
$payloadHash = (Get-FileHash -LiteralPath $payloadPath -Algorithm SHA256).Hash
[IO.File]::WriteAllText($stampPath, $payloadHash + "`n", (New-Object System.Text.UTF8Encoding($false)))
Write-Host ('Payload: ' + [math]::Round((Get-Item -LiteralPath $payloadPath).Length / 1MB, 2) + ' МБ, версия ' + $easyVersion)

# ---------------------------------------------------------------------------
#  Компиляция
# ---------------------------------------------------------------------------
$csc = Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (-not (Test-Path -LiteralPath $csc)) {
    $csc = Join-Path $env:SystemRoot 'Microsoft.NET\Framework\v4.0.30319\csc.exe'
}
if (-not (Test-Path -LiteralPath $csc)) {
    throw 'Не найден csc.exe (.NET Framework 4.x).'
}

Write-Host 'Компилирую zapret2-easy.exe ...'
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
    '/r:System.IO.Compression.dll',
    '/r:System.IO.Compression.FileSystem.dll',

    "/resource:$payloadPath,payload.zip",
    "/resource:$versionPath,payload.version",
    "/resource:$stampPath,payload.stamp",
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
Write-Host ('Готово: ' + $item.FullName + '  (' + [math]::Round($item.Length / 1MB, 2) + ' МБ)')
