<#
  Gui.ps1 — графический интерфейс Zapret2 Easy.

  Запускается из zapret2-easy.exe (один EXE: движок внутри) или напрямую:
    powershell -STA -ExecutionPolicy Bypass -File core\Gui.ps1

  Вся логика — в core\*.ps1 (те же функции, что и в консольном меню Menu.ps1).
  Здесь только оформление: тёмная тема, карточки, свои кнопки и переключатели.

  Служебные ключи для автоматической проверки сборки:
    -SelfTest                 создать окно и закрыть через секунду
    -SelfTestShot <файл.png>  отрисовать окно в файл (за пределами экрана)
    -SelfTestTab <0..5>       какую страницу показать на снимке
#>

param(
    [switch]$SelfTest,
    [string]$SelfTestShot = '',
    [int]$SelfTestTab = 0
)

$ErrorActionPreference = 'Stop'

. (Join-Path $PSScriptRoot 'Common.ps1')
. (Join-Path $PSScriptRoot 'Preset.ps1')
. (Join-Path $PSScriptRoot 'Service.ps1')
. (Join-Path $PSScriptRoot 'Diagnostics.ps1')
. (Join-Path $PSScriptRoot 'Lists.ps1')
. (Join-Path $PSScriptRoot 'Update.ps1')

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

# --- тёмная шапка окна (Windows 10 1809+ и Windows 11)
if (-not ('DarkTitle' -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class DarkTitle
{
    [DllImport("dwmapi.dll", PreserveSig = true)]
    private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int value, int size);

    public static void Apply(IntPtr hwnd)
    {
        int on = 1;
        try { DwmSetWindowAttribute(hwnd, 20, ref on, sizeof(int)); } catch { }
        try { DwmSetWindowAttribute(hwnd, 19, ref on, sizeof(int)); } catch { }
    }
}
"@
}
# --- тёмное меню для выпадающего списка пресетов
if (-not ('DarkMenuRenderer' -as [type])) {
    Add-Type -ReferencedAssemblies @('System.dll', 'System.Drawing.dll', 'System.Windows.Forms.dll') -TypeDefinition @"
using System;
using System.Drawing;
using System.Windows.Forms;

public class DarkColorTable : ProfessionalColorTable
{
    public override Color ToolStripDropDownBackground { get { return ColorTranslator.FromHtml("#171F27"); } }
    public override Color ImageMarginGradientBegin { get { return ColorTranslator.FromHtml("#171F27"); } }
    public override Color ImageMarginGradientMiddle { get { return ColorTranslator.FromHtml("#171F27"); } }
    public override Color ImageMarginGradientEnd { get { return ColorTranslator.FromHtml("#171F27"); } }
    public override Color MenuBorder { get { return ColorTranslator.FromHtml("#26333F"); } }
    public override Color MenuItemBorder { get { return ColorTranslator.FromHtml("#2EA043"); } }
    public override Color MenuItemSelected { get { return ColorTranslator.FromHtml("#22303C"); } }
    public override Color MenuItemSelectedGradientBegin { get { return ColorTranslator.FromHtml("#22303C"); } }
    public override Color MenuItemSelectedGradientEnd { get { return ColorTranslator.FromHtml("#22303C"); } }
}

public class DarkMenuRenderer : ToolStripProfessionalRenderer
{
    public DarkMenuRenderer() : base(new DarkColorTable()) { }
    protected override void OnRenderItemText(ToolStripItemTextRenderEventArgs e)
    {
        e.TextColor = e.Item.Selected ? Color.White : ColorTranslator.FromHtml("#E8EEF5");
        base.OnRenderItemText(e);
    }
}
"@
}


# ---------------------------------------------------------------------------
#  Права администратора
# ---------------------------------------------------------------------------
$script:IsAdmin = Test-EasyAdmin
if (-not $script:IsAdmin -and -not ($SelfTest -or $SelfTestShot -ne '')) {
    # обычный запуск без прав: перезапускаемся с повышением (служба требует админа)
    try {
        Start-Process -FilePath 'powershell.exe' -Verb RunAs -ArgumentList @(
            '-NoProfile', '-ExecutionPolicy', 'Bypass', '-STA', '-File', ('"' + $PSCommandPath + '"')
        ) | Out-Null
    } catch { }
    exit 0
}
# ---------------------------------------------------------------------------
#  Журнал: Write-EasyLog -> очередь -> поле в окне
# ---------------------------------------------------------------------------
$script:LogQueue    = New-Object 'System.Collections.Concurrent.ConcurrentQueue[string]'
$script:EasyLogSink = { param($line, $level) $script:LogQueue.Enqueue([string]$line) }
$script:Ui          = @{}
$script:ListEditors = @{}
$script:SuppressDrain = $false

function Show-UiError {
    param([string]$Text)
    [void][System.Windows.Forms.MessageBox]::Show($Text, 'Zapret2 Easy', 'OK', 'Error')
}

function Confirm-Ui {
    param([string]$Text)
    return ([System.Windows.Forms.MessageBox]::Show($Text, 'Zapret2 Easy', 'YesNo', 'Question') -eq 'Yes')
}

function Invoke-UiBusy {
    param([scriptblock]$Action)
    $form = $script:Ui.Form
    try {
        if ($form) { $form.Cursor = [System.Windows.Forms.Cursors]::WaitCursor }
        [System.Windows.Forms.Application]::DoEvents()
        & $Action
    } catch {
        Write-EasyLog ('Ошибка: ' + $_.Exception.Message) 'ERR'
    } finally {
        if ($form) { $form.Cursor = [System.Windows.Forms.Cursors]::Default }
    }
}

function Receive-UiLog {
    $box = $script:Ui.LogBox
    if (-not $box) { return }
    if ($script:SuppressDrain) { return }
    $sb = New-Object System.Text.StringBuilder
    $line = ''
    $count = 0
    while ($count -lt 400) {
        if (-not $script:LogQueue.TryDequeue([ref]$line)) { break }
        [void]$sb.AppendLine($line)
        $count++
    }
    if ($count -eq 0) { return }
    if ($box.TextLength -gt 200000) {
        $keep = $box.Text.Substring($box.TextLength - 100000)
        $box.Text = '... старые строки убраны ...' + [Environment]::NewLine + $keep
    }
    $box.AppendText($sb.ToString())
    if ($script:Ui.ChkAutoScroll -and $script:Ui.ChkAutoScroll.Tag.Checked) {
        $box.SelectionStart = $box.TextLength
        $box.ScrollToCaret()
    }
}

function Clear-UiLog {
    $script:Ui.LogBox.Clear()
    $line = ''
    while ($script:LogQueue.TryDequeue([ref]$line)) { }
}

# ---------------------------------------------------------------------------
#  Идентификатор приложения для панели задач.
#  Без него Windows группирует окно под powershell.exe и рисует его иконку,
#  даже если у формы задан свой Icon.
# ---------------------------------------------------------------------------
if (-not ('AppUserModel' -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class AppUserModel
{
    [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = false)]
    public static extern void SetCurrentProcessExplicitAppUserModelID(string appID);
}
"@
}
try { [AppUserModel]::SetCurrentProcessExplicitAppUserModelID('Boltorev.Zapret2Easy') } catch { }
# ---------------------------------------------------------------------------
#  Оформление
# ---------------------------------------------------------------------------
$script:T = [ordered]@{
    Bg        = '#0E1318'
    Side      = '#121820'
    Card      = '#171F27'
    Card2     = '#1D2731'
    CardHot   = '#22303C'
    Border    = '#26333F'
    Text      = '#E8EEF5'
    Dim       = '#8FA0B3'
    Accent    = '#2EA043'
    AccentHot = '#3FB950'
    AccentDim = '#1F6F32'
    Danger    = '#D29922'
    Error     = '#DA3633'
    Ok        = '#3FB950'
    Warn      = '#D29922'
}

function C([string]$hex) { return [System.Drawing.ColorTranslator]::FromHtml($hex) }

$script:FontBase   = New-Object System.Drawing.Font('Segoe UI', 9.5)
$script:FontSmall  = New-Object System.Drawing.Font('Segoe UI', 8.5)
$script:FontBold   = New-Object System.Drawing.Font('Segoe UI Semibold', 10)
$script:FontBig    = New-Object System.Drawing.Font('Segoe UI Semibold', 15)
$script:FontHuge   = New-Object System.Drawing.Font('Segoe UI Semibold', 20)
$script:FontMono   = New-Object System.Drawing.Font('Consolas', 9)
$script:FontLabel  = New-Object System.Drawing.Font('Segoe UI Semibold', 8)

function New-RoundPath {
    param([System.Drawing.RectangleF]$Rect, [single]$Radius)
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $Radius * 2
    if ($d -le 0) {
        $path.AddRectangle($Rect)
        return $path
    }
    $path.AddArc($Rect.X, $Rect.Y, $d, $d, 180, 90)
    $path.AddArc($Rect.Right - $d, $Rect.Y, $d, $d, 270, 90)
    $path.AddArc($Rect.Right - $d, $Rect.Bottom - $d, $d, $d, 0, 90)
    $path.AddArc($Rect.X, $Rect.Bottom - $d, $d, $d, 90, 90)
    $path.CloseFigure()
    return $path
}

<# Цвет фона для отрисовки: идём вверх, пока родитель прозрачный. #>
function Get-PaintBg {
    param($Control)
    $p = $Control.Parent
    while ($p) {
        if ($p.Tag -is [hashtable] -and $p.Tag.ContainsKey('PaintBg')) { return $p.Tag.PaintBg }
        $c = $p.BackColor
        if ($c.A -gt 0) { return $c }
        $p = $p.Parent
    }
    return (C $script:T.Bg)
}
<# Заливка скруглённого прямоугольника цветом родителя (для чистых углов). #>
function Fill-Parent {
    param($Graphics, $Control)
    $parentColor = $Control.Parent.BackColor
    if ($parentColor.A -eq 0) { $parentColor = C $script:T.Card }
    $Graphics.Clear($parentColor)
}

<# Карточка: скруглённая панель с тонкой рамкой и заголовком. #>
function New-Card {
    param($Parent, [string]$Title, [int]$X, [int]$Y, [int]$W, [int]$H)

    $card = New-Object System.Windows.Forms.Panel
    $card.Location = New-Object System.Drawing.Point($X, $Y)
    $card.Size = New-Object System.Drawing.Size($W, $H)
    $card.BackColor = [System.Drawing.Color]::Transparent
    $card.Tag = @{ PaintBg = (C $script:T.Card) }
    $card.Add_Paint({
        param($s, $e)
        $g = $e.Graphics
        $g.SmoothingMode = 'AntiAlias'
        $g.Clear((Get-PaintBg $s))
        $rect = New-Object System.Drawing.RectangleF(0.5, 0.5, ($s.Width - 1.5), ($s.Height - 1.5))
        $path = New-RoundPath -Rect $rect -Radius 10
        $brush = New-Object System.Drawing.SolidBrush((C $script:T.Card))
        $g.FillPath($brush, $path)
        $brush.Dispose()
        $pen = New-Object System.Drawing.Pen((C $script:T.Border), 1)
        $g.DrawPath($pen, $path)
        $pen.Dispose()
        $path.Dispose()
    })

    if ($Title -ne '') {
        $label = New-Object System.Windows.Forms.Label
        $label.Text = $Title.ToUpperInvariant()
        $label.Font = $script:FontLabel
        $label.ForeColor = C $script:T.Dim
        $label.Location = New-Object System.Drawing.Point(16, 12)
        $label.AutoSize = $true
        $label.BackColor = [System.Drawing.Color]::Transparent
        [void]$card.Controls.Add($label)
    }
    [void]$Parent.Controls.Add($card)
    return $card
}

function New-UiLabel {
    param($Parent, [string]$Text, [int]$X, [int]$Y, [int]$W, [int]$H, [string]$Color = '', $Font = $null, [string]$Align = 'TopLeft')
    $l = New-Object System.Windows.Forms.Label
    $l.Text = $Text
    if ($Color -eq '') { $Color = $script:T.Text }
    $l.ForeColor = C $Color
    if ($Font) { $l.Font = $Font } else { $l.Font = $script:FontBase }
    $l.Location = New-Object System.Drawing.Point($X, $Y)
    $l.Size = New-Object System.Drawing.Size($W, $H)
    $l.TextAlign = $Align
    $l.BackColor = [System.Drawing.Color]::Transparent
    [void]$Parent.Controls.Add($l)
    return $l
}

<# Кнопка. Виды: primary (зелёная), secondary (с рамкой), ghost (текст), danger. #>
function New-UiButton {
    param($Parent, [string]$Text, [string]$Kind, [int]$X, [int]$Y, [int]$W, [int]$H, [string]$Icon = '')

    $b = New-Object System.Windows.Forms.Panel
    $b.Location = New-Object System.Drawing.Point($X, $Y)
    $b.Size = New-Object System.Drawing.Size($W, $H)
    $b.BackColor = [System.Drawing.Color]::Transparent
    $b.Cursor = [System.Windows.Forms.Cursors]::Hand
    $b.Tag = @{ Kind = $Kind; Text = $Text; Icon = $Icon; Hot = $false; Down = $false; Enabled = $true }

    $b.Add_Paint({
        param($s, $e)
        $t = $script:T
        $st = $s.Tag
        $g = $e.Graphics
        $g.SmoothingMode = 'AntiAlias'
        $g.Clear((Get-PaintBg $s))

        $alpha = 255
        if (-not $st.Enabled) { $alpha = 90 }
        $rect = New-Object System.Drawing.RectangleF(0.5, 0.5, ($s.Width - 1.5), ($s.Height - 1.5))
        $path = New-RoundPath -Rect $rect -Radius 7

        $fill = $null
        $penColor = $null
        $textColor = $t.Text
        switch ($st.Kind) {
            'primary' {
                $fill = $t.Accent
                if ($st.Hot) { $fill = $t.AccentHot }
                if ($st.Down) { $fill = $t.AccentDim }
                $textColor = '#FFFFFF'
            }
            'secondary' {
                $fill = $t.Card2
                if ($st.Hot) { $fill = $t.CardHot }
                $penColor = $t.Border
            }
            'danger' {
                $fill = 'transparent'
                if ($st.Hot) { $fill = $t.Card2 }
                $penColor = $t.Border
                $textColor = $t.Error
            }
            default {
                $fill = 'transparent'
                if ($st.Hot) { $fill = $t.Card2 }
                $textColor = $t.Dim
            }
        }

        if ($fill -ne 'transparent' -and $fill -ne $null) {
            $color = C $fill
            if ($alpha -lt 255) { $color = [System.Drawing.Color]::FromArgb($alpha, $color) }
            $brush = New-Object System.Drawing.SolidBrush($color)
            $g.FillPath($brush, $path)
            $brush.Dispose()
        }
        if ($penColor) {
            $pen = New-Object System.Drawing.Pen((C $penColor), 1)
            $g.DrawPath($pen, $path)
            $pen.Dispose()
        }

        $tc = C $textColor
        if ($alpha -lt 255) { $tc = [System.Drawing.Color]::FromArgb($alpha, $tc) }
        $textBrush = New-Object System.Drawing.SolidBrush($tc)
        $format = New-Object System.Drawing.StringFormat
        $format.Alignment = 'Center'
        $format.LineAlignment = 'Center'
        $label = $st.Text
        if ($st.Icon -ne '') { $label = $st.Icon + '  ' + $label }
        $font = New-Object System.Drawing.Font('Segoe UI Semibold', 9)
        $g.DrawString($label, $font, $textBrush, (New-Object System.Drawing.RectangleF(0, 0, $s.Width, $s.Height)), $format)
        $font.Dispose()
        $textBrush.Dispose()
        $path.Dispose()
    })

    $b.Add_MouseEnter({ param($s, $e) $s.Tag.Hot = $true; $s.Invalidate() })
    $b.Add_MouseLeave({ param($s, $e) $s.Tag.Hot = $false; $s.Tag.Down = $false; $s.Invalidate() })
    $b.Add_MouseDown({ param($s, $e) if ($s.Tag.Enabled) { $s.Tag.Down = $true; $s.Invalidate() } })
    $b.Add_MouseUp({ param($s, $e) $s.Tag.Down = $false; $s.Invalidate() })

    [void]$Parent.Controls.Add($b)
    return $b
}

function Set-UiButtonEnabled {
    param($Button, [bool]$Enabled)
    $Button.Tag.Enabled = $Enabled
    try { $Button.Enabled = $Enabled } catch { }
    $Button.Cursor = if ($Enabled) { [System.Windows.Forms.Cursors]::Hand } else { [System.Windows.Forms.Cursors]::Default }
    $Button.Invalidate()
}

<# Переключатель-тумблер с подписью. #>
function New-UiToggle {
    param($Parent, [string]$Text, [bool]$Checked, [int]$X, [int]$Y, [int]$W = 0)

    $panel = New-Object System.Windows.Forms.Panel
    $panel.Location = New-Object System.Drawing.Point($X, $Y)
    if ($W -le 0) { $W = 420 }
    $panel.Size = New-Object System.Drawing.Size($W, 26)
    $panel.BackColor = [System.Drawing.Color]::Transparent
    $panel.Cursor = [System.Windows.Forms.Cursors]::Hand
    $panel.Tag = @{ Checked = $Checked; Text = $Text }

    $panel.Add_Paint({
        param($s, $e)
        $t = $script:T
        $g = $e.Graphics
        $g.SmoothingMode = 'AntiAlias'
        $g.Clear((Get-PaintBg $s))

        $w = 38; $h = 20; $top = [int](($s.Height - $h) / 2)
        $track = New-Object System.Drawing.RectangleF(0.5, ($top + 0.5), ($w - 1), ($h - 1))
        $path = New-RoundPath -Rect $track -Radius 10
        $color = if ($s.Tag.Checked) { $t.Accent } else { $t.CardHot }
        $brush = New-Object System.Drawing.SolidBrush((C $color))
        $g.FillPath($brush, $path)
        $brush.Dispose()
        $pen = New-Object System.Drawing.Pen((C $t.Border), 1)
        $g.DrawPath($pen, $path)
        $pen.Dispose()
        $path.Dispose()

        $knob = 14
        $kx = if ($s.Tag.Checked) { ($w - $knob - 3) } else { 3 }
        $kpath = New-Object System.Drawing.Drawing2D.GraphicsPath
        $kpath.AddEllipse($kx, ($top + 3), $knob, $knob)
        $kbrush = New-Object System.Drawing.SolidBrush((C $(if ($s.Tag.Checked) { '#FFFFFF' } else { $t.Dim })))
        $g.FillPath($kbrush, $kpath)
        $kbrush.Dispose()
        $kpath.Dispose()

        $textBrush = New-Object System.Drawing.SolidBrush((C $t.Text))
        $g.DrawString($s.Tag.Text, $script:FontBase, $textBrush, ($w + 10), ($top - 1))
        $textBrush.Dispose()
    })

    $panel.Add_Click({
        param($s, $e)
        $s.Tag.Checked = -not $s.Tag.Checked
        $s.Invalidate()
    })

    [void]$Parent.Controls.Add($panel)
    return $panel
}

<# Текстовое поле в скруглённой рамке. #>
function New-UiInput {
    param($Parent, [string]$Text, [int]$X, [int]$Y, [int]$W, [int]$H = 28, [switch]$Password)

    $wrap = New-Object System.Windows.Forms.Panel
    $wrap.Location = New-Object System.Drawing.Point($X, $Y)
    $wrap.Size = New-Object System.Drawing.Size($W, $H)
    $wrap.BackColor = [System.Drawing.Color]::Transparent
    $wrap.Tag = @{ Focus = $false }
    $wrap.Add_Paint({
        param($s, $e)
        $g = $e.Graphics
        $g.SmoothingMode = 'AntiAlias'
        $g.Clear((Get-PaintBg $s))
        $rect = New-Object System.Drawing.RectangleF(0.5, 0.5, ($s.Width - 1.5), ($s.Height - 1.5))
        $path = New-RoundPath -Rect $rect -Radius 6
        $brush = New-Object System.Drawing.SolidBrush((C $script:T.Card2))
        $g.FillPath($brush, $path)
        $brush.Dispose()
        $penColor = if ($s.Tag.Focus) { $script:T.Accent } else { $script:T.Border }
        $pen = New-Object System.Drawing.Pen((C $penColor), 1)
        $g.DrawPath($pen, $path)
        $pen.Dispose()
        $path.Dispose()
    })

    $box = New-Object System.Windows.Forms.TextBox
    $box.Text = $Text
    $box.BorderStyle = 'None'
    $box.BackColor = C $script:T.Card2
    $box.ForeColor = C $script:T.Text
    $box.Font = $script:FontBase
    $box.Location = New-Object System.Drawing.Point(8, ([int](($H - 18) / 2)))
    $box.Size = New-Object System.Drawing.Size(($W - 16), 18)
    if ($Password) { $box.UseSystemPasswordChar = $true }
    $box.Add_GotFocus({ param($s, $e) $s.Parent.Tag.Focus = $true; $s.Parent.Invalidate() })
    $box.Add_LostFocus({ param($s, $e) $s.Parent.Tag.Focus = $false; $s.Parent.Invalidate() })
    [void]$wrap.Controls.Add($box)
    [void]$Parent.Controls.Add($wrap)
    return $box
}

<# Кнопка бокового меню с полоской-акцентом. #>
function New-UiNav {
    param($Parent, [string]$Text, [int]$X, [int]$Y, [int]$W, [int]$H = 42)

    $b = New-Object System.Windows.Forms.Panel
    $b.Location = New-Object System.Drawing.Point($X, $Y)
    $b.Size = New-Object System.Drawing.Size($W, $H)
    $b.BackColor = [System.Drawing.Color]::Transparent
    $b.Cursor = [System.Windows.Forms.Cursors]::Hand
    $b.Tag = @{ Text = $Text; Active = $false; Hot = $false }

    $b.Add_Paint({
        param($s, $e)
        $t = $script:T
        $g = $e.Graphics
        $g.SmoothingMode = 'AntiAlias'
        $g.Clear((Get-PaintBg $s))
        $rect = New-Object System.Drawing.RectangleF(0.5, 0.5, ($s.Width - 1.5), ($s.Height - 1.5))
        $path = New-RoundPath -Rect $rect -Radius 8
        if ($s.Tag.Active) {
            $brush = New-Object System.Drawing.SolidBrush((C $t.Card2))
            $g.FillPath($brush, $path)
            $brush.Dispose()
        } elseif ($s.Tag.Hot) {
            $brush = New-Object System.Drawing.SolidBrush((C $t.Card))
            $g.FillPath($brush, $path)
            $brush.Dispose()
        }
        $path.Dispose()

        if ($s.Tag.Active) {
            $bar = New-Object System.Drawing.RectangleF(0, 8, 3, ($s.Height - 16))
            $bpath = New-RoundPath -Rect $bar -Radius 1.5
            $bbrush = New-Object System.Drawing.SolidBrush((C $t.Accent))
            $g.FillPath($bbrush, $bpath)
            $bbrush.Dispose()
            $bpath.Dispose()
        }

        $color = if ($s.Tag.Active) { $t.Text } elseif ($s.Tag.Hot) { $t.Text } else { $t.Dim }
        $font = if ($s.Tag.Active) { New-Object System.Drawing.Font('Segoe UI Semibold', 9.5) } else { New-Object System.Drawing.Font('Segoe UI', 9.5) }
        $brush2 = New-Object System.Drawing.SolidBrush((C $color))
        $g.DrawString($s.Tag.Text, $font, $brush2, 16, ([int](($s.Height - 16) / 2) - 1))
        $brush2.Dispose()
        $font.Dispose()
    })

    $b.Add_MouseEnter({ param($s, $e) $s.Tag.Hot = $true; $s.Invalidate() })
    $b.Add_MouseLeave({ param($s, $e) $s.Tag.Hot = $false; $s.Invalidate() })
    [void]$Parent.Controls.Add($b)
    return $b
}

# ---------------------------------------------------------------------------
#  Данные и статус
# ---------------------------------------------------------------------------
function Get-UiStateColor {
    param([string]$State)
    switch ($State) {
        'Running'      { return $script:T.Ok }
        'Stopped'      { return $script:T.Warn }
        'NotInstalled' { return $script:T.Dim }
        default        { return $script:T.Error }
    }
}

function Get-UiServiceShortText {
    param([string]$State)
    switch ($State) {
        'Running'      { return 'Служба работает' }
        'Stopped'      { return 'Служба остановлена' }
        'NotInstalled' { return 'Служба не установлена' }
        default        { return 'Состояние неизвестно' }
    }
}

function Update-UiStatus {
    $u = $script:Ui
    if (-not $u.Form) { return }
    try {
        $state = Get-EasyServiceState
        $s = Get-EasySettings
        $procs = @(Get-EasyWinws2Process)
        $bp = Get-EasyServiceBinaryPath
        $exe = Get-Winws2Path

        $u.Pill.Text = Get-UiServiceShortText $state
        $u.Pill.Color = Get-UiStateColor $state
        $u.Header.Invalidate()

        $u.ValState.Text = Get-UiServiceShortText $state
        $u.ValState.ForeColor = C (Get-UiStateColor $state)
        $u.ValPreset.Text = [string]$s['Preset']
        if ($procs.Count -gt 0) {
            $u.ValProcess.Text = (($procs | ForEach-Object { 'winws2 #' + $_.Id }) -join ', ')
            $u.ValProcess.ForeColor = C $script:T.Ok
        } else {
            $u.ValProcess.Text = 'не запущен'
            $u.ValProcess.ForeColor = C $script:T.Dim
        }
        $u.PathLabel.Text = 'Папка: ' + (Get-EasyRoot)
        if ($bp) { $u.BinPathLabel.Text = 'binPath: ' + $bp }
        else { $u.BinPathLabel.Text = 'binPath: — (служба не установлена)' }

        $warn = ''
        if ($bp) {
            $svcExe = Get-EasyExeFromBinaryPath $bp
            if (Test-EasyServiceImageMissing) {
                $warn = 'Служба указывает на несуществующий файл — нажмите «Переустановить».'
            } elseif ($bp -notlike ('*' + $exe + '*')) {
                $warn = 'Служба привязана к другой папке — нажмите «Переустановить».'
            }
        }
        if ($warn -eq '' -and $state -eq 'Running' -and $procs.Count -eq 0) {
            $warn = 'Служба в состоянии RUNNING, но процесса winws2 нет — переустановите её.'
        }
        $u.WarnLabel.Text = $warn
        $u.WarnLabel.Visible = ($warn -ne '')

        $u.TglIPSet.Tag.Checked = [bool]$s['IPSetFilter']
        $u.TglIPSet.Invalidate()
        if ($u.GameSegs) { Update-UiGameFilter }
        if ($u.InTcp -and -not $u.InTcp.Focused) { $u.InTcp.Text = [string]$s['GameFilterTCP'] }
        if ($u.InUdp -and -not $u.InUdp.Focused) { $u.InUdp.Text = [string]$s['GameFilterUDP'] }

        Set-UiButtonEnabled -Button $u.BtnInstall -Enabled ($state -ne 'Running')
        Set-UiButtonEnabled -Button $u.BtnStop -Enabled ($state -eq 'Running')
        Set-UiButtonEnabled -Button $u.BtnReinstall -Enabled $true
        Set-UiButtonEnabled -Button $u.BtnRemove -Enabled ($state -ne 'NotInstalled')

        $role = 'без прав администратора'
        if ($script:IsAdmin) { $role = 'администратор' }
        $u.StatusRight.Text = ('v' + (Get-EasyVersionInfo)['easy'] + ' · движок ' + (Get-EasyVersionInfo)['engine'] + ' · ' + $role)

        if ($script:Tray) {
            $trayText = 'Zapret2 Easy — ' + (Get-UiServiceShortText $state).ToLowerInvariant()
            if ($trayText.Length -gt 63) { $trayText = $trayText.Substring(0, 63) }
            $script:Tray.Text = $trayText
        }
    } catch {
        Write-EasyLog ('Не удалось обновить статус: ' + $_.Exception.Message) 'WARN'
    }
}

<# Подсветка выбранного режима Game Filter. #>
function Update-UiGameFilter {
    if (-not $script:Ui.GameSegs) { return }
    $mode = Get-EasyGameFilterMode
    foreach ($k in $script:Ui.GameSegs.Keys) {
        $btn = $script:Ui.GameSegs[$k]
        if ($k -eq $mode) { $btn.Tag.Kind = 'primary' } else { $btn.Tag.Kind = 'secondary' }
        $btn.Invalidate()
    }
}

<# Переключение Game Filter: «Выкл», «TCP и UDP», «только TCP», «только UDP». #>
function Set-UiGameFilterMode {
    param([string]$Mode)
    $tcp = ''
    $udp = ''
    if ($script:Ui.PortsRow -and $script:Ui.PortsRow.Visible) {
        $tcp = $script:Ui.InTcp.Text.Trim()
        $udp = $script:Ui.InUdp.Text.Trim()
    }
    Invoke-UiBusy {
        Set-EasyGameFilterMode -Mode $Mode -TcpPorts $tcp -UdpPorts $udp
        Write-EasyLog 'Чтобы применить к работающей службе — нажмите «Переустановить».' 'WARN'
    }
    Update-UiStatus
}

# ---------------------------------------------------------------------------
#  Пресеты
# ---------------------------------------------------------------------------
function Refresh-UiPresets {
    $u = $script:Ui
    if (-not $u.PresetList) { return }
    $script:SuppressPresetSelect = $true
    $settings = Get-EasySettings
    $currentName = [string]$settings['Preset']
    try {
        $u.PresetList.SuspendLayout()
        foreach ($c in @($u.PresetList.Controls)) { $u.PresetList.Controls.Remove($c); $c.Dispose() }
        $choices = @(Get-EasyPresetChoices)
        foreach ($c in $choices) {
            $row = New-Object System.Windows.Forms.Panel
            $row.Size = New-Object System.Drawing.Size(288, 56)
            $row.Margin = New-Object System.Windows.Forms.Padding(0, 0, 0, 4)
            $row.BackColor = [System.Drawing.Color]::Transparent
            $row.Cursor = [System.Windows.Forms.Cursors]::Hand
            $row.Tag = @{ Name = $c.Name; Title = [string]$c.Title; Hot = $false; Active = $false; Current = ($c.Name -eq $currentName); Slow = [bool]$c.Slow }
            $row.Add_Paint({
                param($s, $e)
                $t = $script:T
                $g = $e.Graphics
                $g.SmoothingMode = 'AntiAlias'
                $g.TextRenderingHint = 'ClearTypeGridFit'
                $g.Clear((Get-PaintBg $s))
                $rect = New-Object System.Drawing.RectangleF(0.5, 0.5, ($s.Width - 1.5), ($s.Height - 1.5))
                $path = New-RoundPath -Rect $rect -Radius 9
                if ($s.Tag.Active) {
                    $b = New-Object System.Drawing.SolidBrush((C $t.CardHot))
                    $g.FillPath($b, $path); $b.Dispose()
                    $pen = New-Object System.Drawing.Pen(([System.Drawing.Color]::FromArgb(120, (C $t.Accent))), 1)
                    $g.DrawPath($pen, $path); $pen.Dispose()
                } elseif ($s.Tag.Hot) {
                    $b = New-Object System.Drawing.SolidBrush((C $t.Card2))
                    $g.FillPath($b, $path); $b.Dispose()
                }
                $path.Dispose()
                if ($s.Tag.Active) {
                    $bar = New-Object System.Drawing.RectangleF(0, 10, 3, ($s.Height - 22))
                    $bp2 = New-RoundPath -Rect $bar -Radius 1.5
                    $bb = New-Object System.Drawing.SolidBrush((C $t.Accent))
                    $g.FillPath($bb, $bp2); $bb.Dispose(); $bp2.Dispose()
                }
                # название
                $nameFont = New-Object System.Drawing.Font('Segoe UI Semibold', 11)
                $nameColor = C $t.Text
                if ($s.Tag.Active) { $nameColor = C $t.AccentHot }
                $nameBrush = New-Object System.Drawing.SolidBrush($nameColor)
                $g.DrawString($s.Tag.Name, $nameFont, $nameBrush, 15, 6)
                $nameFont.Dispose()
                $nameBrush.Dispose()

                # описание
                $title = $s.Tag.Title
                $titleFont = New-Object System.Drawing.Font('Segoe UI', 8.5)
                $titleColor = C $t.Dim
                if ($s.Tag.Slow) { $titleColor = C $t.Warn }
                $titleBrush = New-Object System.Drawing.SolidBrush($titleColor)
                $fmt = New-Object System.Drawing.StringFormat
                $fmt.Trimming = 'EllipsisCharacter'
                $fmt.FormatFlags = 'NoWrap'
                $titleRect = New-Object System.Drawing.RectangleF(15, 28, ($s.Width - 44), 18)
                $g.DrawString($title, $titleFont, $titleBrush, $titleRect, $fmt)
                $titleFont.Dispose()
                $titleBrush.Dispose()

                # отметка «применён сейчас»
                if ($s.Tag.Current) {
                    $dot = New-Object System.Drawing.SolidBrush((C $t.Accent))
                    $g.FillEllipse($dot, ($s.Width - 24), 10, 8, 8)
                    $dot.Dispose()
                }
                if ($s.Tag.Slow) {
                    $slowFont = New-Object System.Drawing.Font('Segoe UI Semibold', 7.5)
                    $slowBrush = New-Object System.Drawing.SolidBrush((C $t.Warn))
                    $g.DrawString('медленно', $slowFont, $slowBrush, ($s.Width - 66), 34)
                    $slowFont.Dispose()
                    $slowBrush.Dispose()
                }
            })
            $row.Add_MouseEnter({ param($s, $e) $s.Tag.Hot = $true; $s.Invalidate() })
            $row.Add_MouseLeave({ param($s, $e) $s.Tag.Hot = $false; $s.Invalidate() })
            $row.Add_Click({ param($s, $e) Select-UiPreset -Name $s.Tag.Name })
            [void]$u.PresetList.Controls.Add($row)
        }
    } finally {
        $u.PresetList.ResumeLayout()
        $script:SuppressPresetSelect = $false
    }
    # выпадающий список пресетов (своё меню в стиле приложения)
    $menu = $u.MenuPreset
    if ($menu) {
        $menu.Items.Clear()
        foreach ($c in @(Get-EasyPresetChoices)) {
            $item = New-Object System.Windows.Forms.ToolStripMenuItem
            $item.Text = [string]$c.Name
            $item.Tag = [string]$c.Name
            $item.Add_Click({
                param($s, $e)
                Select-UiPreset -Name ([string]$s.Tag)
                if ($script:Ui.PresetDropdown) { $script:Ui.PresetDropdown.Tag.Open = $false; $script:Ui.PresetDropdown.Invalidate() }
            })
            [void]$menu.Items.Add($item)
        }
    }

    $s = Get-EasySettings
    $wanted = [string]$s['Preset']
    if ($wanted -eq '') { $wanted = 'AUTO' }
    $script:Ui.SelectedPreset = $wanted
    Select-UiPreset -Name $wanted -Silent
}


function Select-UiPreset {
    param([string]$Name, [switch]$Silent)
    if ($Name -eq '') { return }
    $u = $script:Ui
    $script:Ui.SelectedPreset = $Name
    foreach ($row in @($u.PresetList.Controls)) {
        $row.Tag.Active = ($row.Tag.Name -eq $Name)
        $row.Invalidate()
        if ($row.Tag.Active -and $script:Ui.PresetScroll) { try { $script:Ui.PresetScroll.ScrollControlIntoView($row) } catch { } }
    }
    if ($u.PresetDropdown) { $u.PresetDropdown.Tag.Text = $Name; $u.PresetDropdown.Invalidate() }

    try {
        $p = Read-EasyPreset $Name
        $sb = New-Object System.Text.StringBuilder
        [void]$sb.AppendLine('Пресет     : ' + $p.Name)
        if ($p.Meta.ContainsKey('title')) { [void]$sb.AppendLine('Название   : ' + $p.Meta['title']) }
        if ($p.Meta.ContainsKey('desc'))  { [void]$sb.AppendLine('Описание   : ' + $p.Meta['desc']) }
        [void]$sb.AppendLine('Файл       : ' + $p.File)
        $profLine = 'Профилей   : ' + $p.Profiles
        $dropped = (@($p.Dropped | Where-Object { $_ -and ([string]$_).Trim() -ne '' }) -join ', ')
        if ($dropped -ne '') { $profLine += '   (пропущено: ' + $dropped + ')' }
        [void]$sb.AppendLine($profLine)
        [void]$sb.AppendLine('')
        [void]$sb.AppendLine('Аргументы движка:')
        foreach ($a in $p.Args) { [void]$sb.AppendLine('  ' + $a) }
        $u.PresetDetails.Text = $sb.ToString()
        $u.PresetDetails.SelectionStart = 0
    } catch {
        $u.PresetDetails.Text = 'Не удалось прочитать пресет: ' + $_.Exception.Message
    }
}

function Invoke-UiApplyPreset {
    param([string]$Name)
    if ($Name -eq '') { return }

    if ((Get-EasyServiceState) -eq 'NotInstalled') {
        $s = Get-EasySettings
        $s['Preset'] = $Name
        Save-EasySettings $s
        Write-EasyLog ('Пресет сохранён: ' + $Name + '. Служба не установлена — применится при установке.') 'OK'
        Update-UiStatus
        return
    }
    if (-not (Confirm-Ui ('Переустановить службу с пресетом ' + $Name + '?'))) { return }
    Invoke-UiBusy {
        Write-EasyLog ('Применяю пресет: ' + $Name) 'HEAD'
        try { [void](Install-EasyService -Preset $Name) }
        catch { Write-EasyLog ('Установка не удалась: ' + $_.Exception.Message) 'ERR' }
    }
    try { Refresh-UiPresets } catch { }
    Update-UiStatus
}

function Invoke-UiPresetDryRun {
    param([string]$Name)
    if ($Name -eq '') { return }
    Invoke-UiBusy {
        try {
            $p = Read-EasyPreset $Name
            Write-EasyLog ('Проверка ' + $Name + ' (--dry-run) ...') 'INFO'
            $r = Invoke-Winws2 -Arguments $p.Args -DryRun -TimeoutSec 60
            $tail = (@($r.StdOut, $r.StdErr) | Where-Object { $_ -and $_.Trim() -ne '' }) -join ' '
            if ($r.ExitCode -eq 0) {
                Write-EasyLog ('Пресет ' + $Name + ': аргументы приняты (код 0).') 'OK'
            } else {
                Write-EasyLog ('Пресет ' + $Name + ': код ' + $r.ExitCode + '. ' + $tail) 'ERR'
            }
            if ($tail -ne '') { Write-EasyLog ('  вывод: ' + $tail.Trim()) 'DBG' }
        } catch {
            Write-EasyLog ('Проверка ' + $Name + ' не удалась: ' + $_.Exception.Message) 'ERR'
        }
    }
}

function Start-UiPresetTestAll {
    if ($script:Ui.TestProcess -and -not $script:Ui.TestProcess.HasExited) {
        Show-UiError 'Тест уже идёт. Дождитесь окончания.'
        return
    }
    if (-not (Confirm-Ui "Запустить проверку всех пресетов (--dry-run)?`nЭто занимает 2-4 минуты, сеть не затрагивается.")) { return }

    Set-UiButtonEnabled -Button $script:Ui.BtnRunTest -Enabled $false
    $runner = Join-Path $PSScriptRoot 'test-runner.ps1'
    Write-EasyLog 'Тест всех пресетов: запуск test-runner.ps1 -Mode DryRun' 'HEAD'

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = 'powershell.exe'
    $psi.Arguments = '-NoProfile -ExecutionPolicy Bypass -File "' + $runner + '" -Mode DryRun'
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $psi.WorkingDirectory = (Get-EasyRoot)

    $proc = New-Object System.Diagnostics.Process
    $proc.StartInfo = $psi
    $proc.EnableRaisingEvents = $true
    $script:Ui.TestProcess = $proc

    $proc.add_OutputDataReceived({ param($sender, $e) if ($e.Data) { $script:LogQueue.Enqueue('    ' + $e.Data) } })
    $proc.add_ErrorDataReceived({ param($sender, $e) if ($e.Data) { $script:LogQueue.Enqueue('    ' + $e.Data) } })
    $proc.add_Exited({
        $script:LogQueue.Enqueue('Тест всех пресетов завершён.')
        $script:Ui.TestProcess = $null
        try { Set-UiButtonEnabled -Button $script:Ui.BtnRunTest -Enabled $true } catch { }
    })

    try {
        [void]$proc.Start()
        $proc.BeginOutputReadLine()
        $proc.BeginErrorReadLine()
    } catch {
        Set-UiButtonEnabled -Button $script:Ui.BtnRunTest -Enabled $true
        Show-UiError ('Не удалось запустить тест: ' + $_.Exception.Message)
    }
}

# ---------------------------------------------------------------------------
#  Списки
# ---------------------------------------------------------------------------
function Get-UiListPath { param([string]$File) return (Join-Path (Join-Path (Get-EasyRoot) 'lists') $File) }

function Read-UiListData {
    param([string]$File)
    $path = Get-UiListPath $File
    $comments = New-Object System.Collections.Generic.List[string]
    $values   = New-Object System.Collections.Generic.List[string]
    if (Test-Path -LiteralPath $path) {
        foreach ($line in [IO.File]::ReadAllLines($path, [Text.Encoding]::UTF8)) {
            $raw = $line.TrimEnd()
            $v = $raw.Trim()
            if ($v -eq '') { continue }
            if ($v.StartsWith('#')) { $comments.Add($raw); continue }
            $values.Add($v)
        }
    }
    return [PSCustomObject]@{ Comments = $comments; Values = $values }
}

function Read-UiListText {
    param([string]$File)
    $path = Get-UiListPath $File
    if (-not (Test-Path -LiteralPath $path)) { return '' }
    $text = [IO.File]::ReadAllText($path, [Text.Encoding]::UTF8)
    return (($text -replace "`r`n", "`n") -replace "`n", "`r`n")
}

function Save-UiListText {
    param([string]$File, [string]$Text)
    $path = Get-UiListPath $File
    if (-not $Text) { $Text = '' }
    $Text = ($Text -replace "`r`n", "`n") -replace "`r", "`n"
    if ($Text.Length -gt 0 -and -not $Text.EndsWith("`n")) { $Text += "`n" }
    if (Test-Path -LiteralPath $path) {
        Copy-Item -LiteralPath $path -Destination ($path + '.bak') -Force -ErrorAction SilentlyContinue
    }
    [IO.File]::WriteAllText($path, $Text, (New-Object System.Text.UTF8Encoding($false)))
}

function Measure-UiList {
    param([string]$Text, [string]$Kind)
    $lines = @($Text -split "`n" | ForEach-Object { $_.Trim() } | Where-Object { $_ -ne '' -and -not $_.StartsWith('#') })
    $bad = 0
    if ($Kind -eq 'ipset') {
        $bad = @($lines | Where-Object { $_ -notmatch '^[0-9a-fA-F\.\:]+(/[0-9]{1,3})?$' }).Count
    } else {
        $bad = @($lines | Where-Object { $_ -notmatch '^[!^]?[A-Za-z0-9_\.\-]+$' }).Count
    }
    return [PSCustomObject]@{ Count = $lines.Count; Bad = $bad }
}

<# Редактируемая таблица-список: значения вводятся и правятся прямо в строках. #>
function New-UiListGrid {
    param($Parent, [int]$X, [int]$Y, [int]$W, [int]$H, [string]$Title = 'Значение')

    $g = New-Object System.Windows.Forms.DataGridView
    $g.Location = New-Object System.Drawing.Point($X, $Y)
    $g.Size = New-Object System.Drawing.Size($W, $H)
    $g.BackgroundColor = C $script:T.Side
    $g.GridColor = C $script:T.Border
    $g.BorderStyle = 'None'
    $g.EnableHeadersVisualStyles = $false
    $g.ColumnHeadersVisible = $true
    $g.ColumnHeadersHeight = 24
    $g.ColumnHeadersBorderStyle = [System.Windows.Forms.DataGridViewHeaderBorderStyle]::None
    $g.ColumnHeadersDefaultCellStyle.BackColor = C $script:T.Card2
    $g.ColumnHeadersDefaultCellStyle.ForeColor = C $script:T.Dim
    $g.ColumnHeadersDefaultCellStyle.SelectionBackColor = C $script:T.Card2
    $g.ColumnHeadersDefaultCellStyle.SelectionForeColor = C $script:T.Dim
    $g.ColumnHeadersDefaultCellStyle.Font = $script:FontSmall
    $g.ColumnHeadersDefaultCellStyle.Padding = New-Object System.Windows.Forms.Padding(8, 0, 4, 0)
    $g.RowHeadersVisible = $false
    $g.AllowUserToAddRows = $true
    $g.AllowUserToDeleteRows = $true
    $g.AllowUserToResizeRows = $false
    $g.AllowUserToResizeColumns = $false
    $g.AllowUserToOrderColumns = $false
    $g.MultiSelect = $true
    $g.SelectionMode = [System.Windows.Forms.DataGridViewSelectionMode]::FullRowSelect
    $g.AutoSizeColumnsMode = [System.Windows.Forms.DataGridViewAutoSizeColumnsMode]::Fill
    $g.EditMode = [System.Windows.Forms.DataGridViewEditMode]::EditOnKeystrokeOrF2
    $g.RowTemplate.Height = 26
    $g.ColumnHeadersHeightSizeMode = [System.Windows.Forms.DataGridViewColumnHeadersHeightSizeMode]::DisableResizing

    $col = New-Object System.Windows.Forms.DataGridViewTextBoxColumn
    $col.HeaderText = $Title
    $col.AutoSizeMode = [System.Windows.Forms.DataGridViewAutoSizeColumnMode]::Fill
    $col.SortMode = [System.Windows.Forms.DataGridViewColumnSortMode]::NotSortable
    $col.Resizable = [System.Windows.Forms.DataGridViewTriState]::False
    $col.DefaultCellStyle.Padding = New-Object System.Windows.Forms.Padding(8, 0, 4, 0)
    [void]$g.Columns.Add($col)

    $g.DefaultCellStyle.BackColor = C $script:T.Side
    $g.DefaultCellStyle.ForeColor = C $script:T.Text
    $g.DefaultCellStyle.Font = $script:FontBase
    $g.DefaultCellStyle.SelectionBackColor = C $script:T.CardHot
    $g.DefaultCellStyle.SelectionForeColor = C $script:T.Text
    $g.AlternatingRowsDefaultCellStyle.BackColor = C $script:T.Side
    $g.AlternatingRowsDefaultCellStyle.ForeColor = C $script:T.Text
    $g.AlternatingRowsDefaultCellStyle.SelectionBackColor = C $script:T.CardHot
    $g.AlternatingRowsDefaultCellStyle.SelectionForeColor = C $script:T.Text

    [void]$Parent.Controls.Add($g)
    return $g
}

function Get-UiGridValues {
    param($Grid)
    if (-not $Grid) { return @() }
    try { [void]$Grid.EndEdit() } catch { }
    $out = New-Object System.Collections.Generic.List[string]
    foreach ($row in $Grid.Rows) {
        if ($row.IsNewRow) { continue }
        $v = ''
        if ($row.Cells.Count -gt 0 -and $null -ne $row.Cells[0].Value) {
            $v = ([string]$row.Cells[0].Value).Trim()
        }
        if ($v -ne '') { $out.Add($v) }
    }
    return $out.ToArray()
}

function Set-UiGridValues {
    param($Grid, $Values)
    try { [void]$Grid.CancelEdit() } catch { }
    $Grid.AllowUserToAddRows = $false
    try { $Grid.Rows.Clear() } finally { }
    foreach ($v in @($Values)) {
        $t = ([string]$v).Trim()
        if ($t -ne '') { [void]$Grid.Rows.Add([string]$t) }
    }
    $Grid.AllowUserToAddRows = $true
}

function Join-UiListText {
    param($Comments, $Values)
    $all = New-Object System.Collections.Generic.List[string]
    foreach ($c in @($Comments)) {
        if ($null -ne $c -and ([string]$c).Trim() -ne '') { $all.Add([string]$c) }
    }
    foreach ($v in @($Values)) {
        $t = ([string]$v).Trim()
        if ($t -ne '') { $all.Add($t) }
    }
    return ($all -join "`n")
}

function Get-UiListEditorText {
    param($Ed)
    if (-not $Ed) { return '' }
    return (Join-UiListText -Comments $Ed.Comments -Values @(Get-UiGridValues $Ed.Grid))
}

function Add-UiListItems {
    param([string]$File, $Items)
    $ed = $script:ListEditors[$File]
    if (-not $ed) { return }
    $current = @(Get-UiGridValues $ed.Grid)
    $seen = @{}
    foreach ($x in $current) {
        $k = ([string]$x).Trim().ToLowerInvariant()
        if ($k -ne '') { $seen[$k] = $true }
    }
    $vals = New-Object System.Collections.Generic.List[string]
    foreach ($x in $current) { $vals.Add([string]$x) }
    $added = 0
    foreach ($p in @($Items)) {
        $name = ([string]$p).Trim()
        if ($name -eq '') { continue }
        $k = $name.ToLowerInvariant()
        if ($seen.ContainsKey($k)) { continue }
        $seen[$k] = $true
        $vals.Add($name)
        $added++
    }
    if ($added -gt 0) {
        Set-UiGridValues -Grid $ed.Grid -Values $vals.ToArray()
        Update-UiListCounter $File
        $what = 'доменов'
        if ($ed.Kind -eq 'ipset') { $what = 'IP/подсетей' }
        Write-EasyLog ('Добавлено ' + $what + ': ' + $added + '. Не забудьте «Сохранить».') 'OK'
    } else {
        Write-EasyLog 'Все выбранные записи уже есть в вашем списке.' 'INFO'
    }
}

function Update-UiListCounter {
    param([string]$File)
    $ed = $script:ListEditors[$File]
    if (-not $ed) { return }
    $values = @(Get-UiGridValues $ed.Grid)
    $m = Measure-UiList -Text ($values -join "`n") -Kind $ed.Kind
    $text = 'записей: ' + $m.Count
    if ($m.Bad -gt 0) {
        $text += '   ·   подозрительных: ' + $m.Bad
        $ed.Counter.ForeColor = C $script:T.Warn
    } else {
        $ed.Counter.ForeColor = C $script:T.Dim
    }
    $ed.Counter.Text = $text
}

# ---------------------------------------------------------------------------
#  Отчёт
# ---------------------------------------------------------------------------
function Get-UiTailText {
    param([string]$Path, [int]$Lines = 200)
    if (-not (Test-Path -LiteralPath $Path)) { return '(файла нет)' }
    try { return ((Get-Content -LiteralPath $Path -Tail $Lines -Encoding UTF8) -join [Environment]::NewLine) }
    catch { return '(ошибка чтения: ' + $_.Exception.Message + ')' }
}

function New-UiReport {
    $v = Get-EasyVersionInfo
    $s = Get-EasySettings
    $state = Get-EasyServiceState
    $bp = Get-EasyServiceBinaryPath
    $procs = @(Get-EasyWinws2Process)

    $sb = New-Object System.Text.StringBuilder
    [void]$sb.AppendLine('Zapret2 Easy — отчёт')
    [void]$sb.AppendLine('создан: ' + (Get-Date).ToString('yyyy-MM-dd HH:mm:ss'))
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine('=== Версии ===')
    [void]$sb.AppendLine('easy   : ' + $v['easy'])
    [void]$sb.AppendLine('engine : ' + $v['engine'])
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine('=== Окружение ===')
    [void]$sb.AppendLine('Windows     : ' + [Environment]::OSVersion.VersionString)
    [void]$sb.AppendLine('админ       : ' + (Test-EasyAdmin))
    [void]$sb.AppendLine('папка       : ' + (Get-EasyRoot))
    [void]$sb.AppendLine('путь-проблемы: ' + ((@(Test-EasyPath)) -join '; '))
    [void]$sb.AppendLine('PS          : ' + $PSVersionTable.PSVersion)
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine('=== Служба ===')
    [void]$sb.AppendLine('состояние   : ' + $state)
    [void]$sb.AppendLine('binPath     : ' + $bp)
    [void]$sb.AppendLine('процессы    : ' + (($procs | ForEach-Object { 'winws2#' + $_.Id }) -join ', '))
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine('=== Настройки ===')
    [void]$sb.AppendLine('пресет      : ' + $s['Preset'])
    [void]$sb.AppendLine('IPSet Filter: ' + $s['IPSetFilter'])
    [void]$sb.AppendLine('Game Filter : ' + $s['GameFilter'] + ' TCP=' + $s['GameFilterTCP'] + ' UDP=' + $s['GameFilterUDP'])
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine('=== Списки ===')
    foreach ($f in @(Get-ChildItem -LiteralPath (Join-Path (Get-EasyRoot) 'lists') -Filter '*.txt' -File -ErrorAction SilentlyContinue | Sort-Object Name)) {
        $n = @(Get-Content -LiteralPath $f.FullName -ErrorAction SilentlyContinue |
               Where-Object { $_.Trim() -ne '' -and -not $_.Trim().StartsWith('#') }).Count
        [void]$sb.AppendLine(('  {0,-26} {1,7}' -f $f.Name, $n))
    }
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine('=== Журнал (хвост) ===')
    [void]$sb.AppendLine((Get-UiTailText (Join-Path (Get-EasyLogDir) 'zapret-easy.log') 300))

    $path = Join-Path (Get-EasyLogDir) ('report-' + (Get-Date).ToString('yyyyMMdd-HHmmss') + '.txt')
    [IO.File]::WriteAllText($path, $sb.ToString(), (New-Object System.Text.UTF8Encoding($false)))
    Write-EasyLog ('Отчёт сохранён: ' + $path) 'OK'
    return $path
}

# ---------------------------------------------------------------------------
#  Окно
# ---------------------------------------------------------------------------
[System.Windows.Forms.Application]::EnableVisualStyles()
[System.Windows.Forms.Application]::SetCompatibleTextRenderingDefault($false)

$form = New-Object System.Windows.Forms.Form
$form.Text = 'Zapret2 Easy'
$form.Size = New-Object System.Drawing.Size(1200, 830)
$form.MinimumSize = New-Object System.Drawing.Size(1040, 700)
$form.StartPosition = 'CenterScreen'
$form.BackColor = C $script:T.Bg
$form.Font = $script:FontBase
$form.ForeColor = C $script:T.Text
$script:Ui.Form = $form

$version = Get-EasyVersionInfo
$script:AppVersion = 'v' + $version['easy']
$form.Text = 'Zapret2 Easy ' + $script:AppVersion

# иконка окна и панели задач — та же, что у exe (щит с молнией)
$script:IconPath = Join-Path (Split-Path -Parent $PSScriptRoot) 'app.ico'
if (-not (Test-Path -LiteralPath $script:IconPath)) { $script:IconPath = Join-Path (Get-EasyRoot) 'app.ico' }
if (Test-Path -LiteralPath $script:IconPath) {
    try { $form.Icon = New-Object System.Drawing.Icon($script:IconPath) } catch { }
}
$script:Ui.UpdatePill = @{ Available = $false; Text = ''; X = 0; Y = 0; W = 0; H = 0 }

# ---------------------------------------------------------------------------
#  Значок в области уведомлений (трей)
#  В тестовых прогонах не создаём, чтобы не оставлять мусорных значков.
# ---------------------------------------------------------------------------
$script:ReallyExit = $false
if (-not ($SelfTest -or $SelfTestShot -ne '')) {
    $trayMenu = New-Object System.Windows.Forms.ContextMenuStrip
    $trayMenu.Renderer = New-Object DarkMenuRenderer
    $trayMenu.BackColor = C $script:T.Card
    $trayMenu.ForeColor = C $script:T.Text
    $trayMenu.ShowImageMargin = $false
    $trayMenu.Font = $script:FontBase

    $miOpen = $trayMenu.Items.Add('Открыть окно')
    $miOpen.Font = New-Object System.Drawing.Font('Segoe UI Semibold', 9)
    $miOpen.Add_Click({ Show-UiFromTray })

    [void]$trayMenu.Items.Add('-')

    $miStart = $trayMenu.Items.Add('Установить и запустить')
    $miStart.Add_Click({
        Invoke-UiBusy {
            $preset = [string](Get-EasySettings)['Preset']
            try { [void](Install-EasyService -Preset $preset) }
            catch { Write-EasyLog ('Установка не удалась: ' + $_.Exception.Message) 'ERR' }
        }
        Update-UiStatus
    })

    $miStop = $trayMenu.Items.Add('Остановить службу')
    $miStop.Add_Click({ Invoke-UiBusy { [void](Stop-EasyService) }; Update-UiStatus })

    $miReinstall = $trayMenu.Items.Add('Переустановить')
    $miReinstall.Add_Click({
        Invoke-UiBusy {
            $preset = [string](Get-EasySettings)['Preset']
            try { [void](Install-EasyService -Preset $preset) }
            catch { Write-EasyLog ('Переустановка не удалась: ' + $_.Exception.Message) 'ERR' }
        }
        Update-UiStatus
    })

    [void]$trayMenu.Items.Add('-')

    $miExit = $trayMenu.Items.Add('Выход')
    $miExit.Add_Click({
        $script:ReallyExit = $true
        if ($script:Tray) { $script:Tray.Visible = $false; $script:Tray.Dispose() }
        $script:Ui.Form.Close()
    })

    $script:Tray = New-Object System.Windows.Forms.NotifyIcon
    if ($form.Icon) { $script:Tray.Icon = $form.Icon } else { $script:Tray.Icon = [System.Drawing.SystemIcons]::Shield }
    $script:Tray.Text = 'Zapret2 Easy'
    $script:Tray.ContextMenuStrip = $trayMenu
    $script:Tray.Visible = $true
    $script:Tray.Add_DoubleClick({ Show-UiFromTray })
    $script:Tray.Add_MouseClick({ param($s, $e) if ($e.Button -eq 'Left') { Show-UiFromTray } })
    $script:Ui.TrayMenu = $trayMenu
    Write-EasyLog 'Значок программы добавлен в область уведомлений.' 'INFO'
}

<# Показать окно из трея. #>
function Show-UiFromTray {
    $f = $script:Ui.Form
    if (-not $f) { return }
    if (-not $f.Visible) { $f.Show() }
    if ($f.WindowState -eq [System.Windows.Forms.FormWindowState]::Minimized) {
        $f.WindowState = [System.Windows.Forms.FormWindowState]::Normal
    }
    $f.Activate()
    $f.BringToFront()
}

# закрытие крестиком прячет окно в трей, выход — через меню значка
$form.Add_FormClosing({
    param($s, $e)
    if (-not $script:ReallyExit -and $script:Tray) {
        $e.Cancel = $true
        $s.Hide()
        try { $script:Tray.ShowBalloonTip(3000, 'Zapret2 Easy', 'Программа работает в области уведомлений. Выход — правой кнопкой по значку.', 'Info') } catch { }
    }
})

# --- шапка
$header = New-Object System.Windows.Forms.Panel
$header.Dock = 'Top'
$header.Height = 78
$header.BackColor = C $script:T.Side
$script:Ui.Header = $header
$script:Ui.Pill = @{ Text = 'Проверка…'; Color = $script:T.Dim }
$header.Add_Paint({
    param($s, $e)
    $t = $script:T
    $g = $e.Graphics
    $g.SmoothingMode = 'AntiAlias'
    $g.Clear((C $t.Side))

    $accentBrush = New-Object System.Drawing.SolidBrush((C $t.Accent))
    $g.FillRectangle($accentBrush, 0, 0, $s.Width, 3)
    $accentBrush.Dispose()

    # логотип: тот же щит с молнией, что у мобильной версии
    $logoSize = 38
    $logo = New-Object System.Drawing.RectangleF(22, 20, $logoSize, $logoSize)
    $logoPath = New-RoundPath -Rect $logo -Radius 10
    $lg = New-Object System.Drawing.SolidBrush((C '#0B3D2E'))
    $g.FillPath($lg, $logoPath)
    $lg.Dispose()
    $logoPath.Dispose()
    $g.SetClip($logo)
    $k = [single]($logoSize / 108.0)
    $lp = { param([single]$x, [single]$y) New-Object System.Drawing.PointF((22 + $x * $k), (20 + $y * $k)) }
    $shield = New-Object System.Drawing.Drawing2D.GraphicsPath
    $shield.AddLine((& $lp 54 18), (& $lp 82 29))
    $shield.AddLine((& $lp 82 29), (& $lp 82 52))
    $shield.AddBezier((& $lp 82 52), (& $lp 82 69), (& $lp 70 82), (& $lp 54 89))
    $shield.AddBezier((& $lp 54 89), (& $lp 38 82), (& $lp 26 69), (& $lp 26 52))
    $shield.AddLine((& $lp 26 52), (& $lp 26 29))
    $shield.CloseFigure()
    $wBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::White)
    $g.FillPath($wBrush, $shield)
    $wBrush.Dispose()
    $shield.Dispose()
    $bolt = New-Object System.Drawing.Drawing2D.GraphicsPath
    $bolt.AddPolygon(@((& $lp 58 30), (& $lp 42 58), (& $lp 52 58), (& $lp 49 78), (& $lp 68 48), (& $lp 57 48)))
    $bBrush = New-Object System.Drawing.SolidBrush((C '#0B3D2E'))
    $g.FillPath($bBrush, $bolt)
    $bBrush.Dispose()
    $bolt.Dispose()
    $g.ResetClip()

    $titleBrush = New-Object System.Drawing.SolidBrush((C $t.Text))
    $titleFont = New-Object System.Drawing.Font('Segoe UI Semibold', 14)
    $g.DrawString('Zapret2 Easy', $titleFont, $titleBrush, 72, 18)
    $titleFont.Dispose()

    $verFont = New-Object System.Drawing.Font('Segoe UI Semibold', 9)
    $verSize = $g.MeasureString($script:AppVersion, $verFont)
    $verBrush = New-Object System.Drawing.SolidBrush((C $t.Accent))
    $g.DrawString($script:AppVersion, $verFont, $verBrush, (72 + 116), 25)
    $verBrush.Dispose()
    $verFont.Dispose()

    $subBrush = New-Object System.Drawing.SolidBrush((C $t.Dim))
    $g.DrawString('DPI-bypass для Windows · движок zapret2 ' + $script:VerEngine, $script:FontSmall, $subBrush, 73, 44)
    $subBrush.Dispose()
    $titleBrush.Dispose()

    # пилюли справа: обновление (если есть) и состояние службы
    $pill = $script:Ui.Pill
    $font = New-Object System.Drawing.Font('Segoe UI Semibold', 9)
    $ph = 28
    $py = [int](($s.Height - $ph) / 2)

    if ($script:Ui.UpdatePill.Available) {
        $text = $script:Ui.UpdatePill.Text
        $size = $g.MeasureString($text, $font)
        $uw = [int]($size.Width + 26)
        $ux = $s.Width - $uw - 26
        $urect = New-Object System.Drawing.RectangleF($ux, $py, $uw, $ph)
        $upath = New-RoundPath -Rect $urect -Radius 14
        $col = C $t.Accent
        $ub = New-Object System.Drawing.SolidBrush(([System.Drawing.Color]::FromArgb(30, $col)))
        $g.FillPath($ub, $upath); $ub.Dispose()
        $up = New-Object System.Drawing.Pen(([System.Drawing.Color]::FromArgb(160, $col)), 1)
        $g.DrawPath($up, $upath); $up.Dispose()
        $upath.Dispose()
        $utb = New-Object System.Drawing.SolidBrush((C $t.Accent))
        $g.DrawString($text, $font, $utb, ($ux + 13), ($py + 5))
        $utb.Dispose()
        $script:Ui.UpdatePill.X = $ux
        $script:Ui.UpdatePill.Y = $py
        $script:Ui.UpdatePill.W = $uw
        $script:Ui.UpdatePill.H = $ph
    }

    $size2 = $g.MeasureString($pill.Text, $font)
    $pw = [int]($size2.Width + 34)
    $px = $s.Width - $pw - 26
    if ($script:Ui.UpdatePill.Available) { $px = $s.Width - $pw - 26 - ($script:Ui.UpdatePill.W + 10) }
    $pillRect = New-Object System.Drawing.RectangleF($px, $py, $pw, $ph)
    $pillPath = New-RoundPath -Rect $pillRect -Radius 14
    $pillColor = C $pill.Color
    $pillBg = [System.Drawing.Color]::FromArgb(38, $pillColor)
    $pillBrush = New-Object System.Drawing.SolidBrush($pillBg)
    $g.FillPath($pillBrush, $pillPath)
    $pillBrush.Dispose()
    $pillPen = New-Object System.Drawing.Pen(([System.Drawing.Color]::FromArgb(110, $pillColor)), 1)
    $g.DrawPath($pillPen, $pillPath)
    $pillPen.Dispose()
    $pillPath.Dispose()

    $dotBrush = New-Object System.Drawing.SolidBrush($pillColor)
    $g.FillEllipse($dotBrush, ($px + 12), ($py + 10), 8, 8)
    $dotBrush.Dispose()

    $pillTextBrush = New-Object System.Drawing.SolidBrush((C $t.Text))
    $g.DrawString($pill.Text, $font, $pillTextBrush, ($px + 26), ($py + 5))
    $pillTextBrush.Dispose()
    $font.Dispose()
})

$header.Add_Click({
    param($s, $e)
    $up = $script:Ui.UpdatePill
    if (-not $up.Available) { return }
    $rect = New-Object System.Drawing.Rectangle($up.X, $up.Y, $up.W, $up.H)
    if ($rect.Contains($e.X, $e.Y)) { try { Start-Process ([string]$up.Url) } catch { } }
})
$header.Add_MouseMove({
    param($s, $e)
    $up = $script:Ui.UpdatePill
    $s.Cursor = [System.Windows.Forms.Cursors]::Default
    if (-not $up.Available) { return }
    $rect = New-Object System.Drawing.Rectangle($up.X, $up.Y, $up.W, $up.H)
    if ($rect.Contains($e.X, $e.Y)) { $s.Cursor = [System.Windows.Forms.Cursors]::Hand }
})
[void]$form.Controls.Add($header)

$footer = New-Object System.Windows.Forms.Panel
$footer.Dock = 'Bottom'
$footer.Height = 26
$footer.BackColor = C $script:T.Side
[void]$form.Controls.Add($footer)
$statusRight = New-Object System.Windows.Forms.Label
$statusRight.Text = 'v' + $version['easy']
$statusRight.Dock = 'Fill'
$statusRight.TextAlign = 'MiddleRight'
$statusRight.Padding = New-Object System.Windows.Forms.Padding(0, 0, 16, 0)
$statusRight.ForeColor = C $script:T.Dim
$statusRight.Font = $script:FontSmall
[void]$footer.Controls.Add($statusRight)
$script:Ui.StatusRight = $statusRight

# --- боковое меню
$sidebar = New-Object System.Windows.Forms.Panel
$sidebar.Dock = 'Left'
$sidebar.Width = 212
$sidebar.BackColor = C $script:T.Side
$sidebar.Padding = New-Object System.Windows.Forms.Padding(12, 18, 12, 12)
[void]$form.Controls.Add($sidebar)

# --- содержимое
$content = New-Object System.Windows.Forms.Panel
$content.Dock = 'Fill'
$content.BackColor = C $script:T.Bg
$content.Padding = New-Object System.Windows.Forms.Padding(20, 18, 20, 12)
[void]$form.Controls.Add($content)
$content.BringToFront()

# --- журнал (низ)
$logPanel = New-Object System.Windows.Forms.Panel
$logPanel.Dock = 'Bottom'
$logPanel.Height = 172
$logPanel.BackColor = C $script:T.Bg
$logPanel.Padding = New-Object System.Windows.Forms.Padding(20, 0, 20, 12)
[void]$content.Controls.Add($logPanel)

$logCard = New-Card -Parent $logPanel -Title 'Журнал' -X 0 -Y 0 -W 920 -H 160
$logCard.Dock = 'Fill'

$logBox = New-Object System.Windows.Forms.TextBox
$logBox.Multiline = $true
$logBox.Dock = 'Fill'
$logBox.ReadOnly = $true
$logBox.ScrollBars = 'Both'
$logBox.WordWrap = $false
$logBox.BorderStyle = 'None'
$logBox.BackColor = C $script:T.Side
$logBox.ForeColor = C $script:T.Text
$logBox.Font = $script:FontMono
$logBox.Location = New-Object System.Drawing.Point(14, 34)
$logBox.Size = New-Object System.Drawing.Size(882, 116)
$logBox.Anchor = 'Top,Left,Right,Bottom'
[void]$logCard.Controls.Add($logBox)
$script:Ui.LogBox = $logBox

$logButtons = New-Object System.Windows.Forms.Panel
$logButtons.Size = New-Object System.Drawing.Size(260, 28)
$logButtonsX = $logCard.Width - 270
$logButtons.Location = New-Object System.Drawing.Point($logButtonsX, 10)
$logButtons.Anchor = 'Top,Right'
$logButtons.BackColor = [System.Drawing.Color]::Transparent
[void]$logCard.Controls.Add($logButtons)

$btnLogClear = New-UiButton -Parent $logButtons -Text 'Очистить' -Kind 'ghost' -X 0 -Y 0 -W 76 -H 26
$btnLogOpen  = New-UiButton -Parent $logButtons -Text 'Файл' -Kind 'ghost' -X 82 -Y 0 -W 60 -H 26
$btnLogCopy  = New-UiButton -Parent $logButtons -Text 'Копия' -Kind 'ghost' -X 148 -Y 0 -W 66 -H 26
$tglAutoScroll = New-UiToggle -Parent $logButtons -Text '' -Checked $true -X 220 -Y 0 -W 40
$tglAutoScroll.Size = New-Object System.Drawing.Size(40, 26)
$script:Ui.ChkAutoScroll = $tglAutoScroll

$contentTop = New-Object System.Windows.Forms.Panel
$contentTop.Dock = 'Fill'
$contentTop.BackColor = C $script:T.Bg
[void]$content.Controls.Add($contentTop)
$contentTop.BringToFront()

# ===========================================================================
#  Страницы
# ===========================================================================
$pages = @{}
function New-Page {
    param([string]$Name)
    $p = New-Object System.Windows.Forms.Panel
    $p.Dock = 'Fill'
    $p.BackColor = C $script:T.Bg
    $p.AutoScroll = $true
    $p.Visible = $false
    [void]$contentTop.Controls.Add($p)
    $script:Pages[$Name] = $p
    return $p
}
$script:Pages = $pages

# --------------------------------------------------------------- Главная
# --------------------------------------------------------------- Главная
$pageHome = New-Page 'home'

$cardState = New-Card -Parent $pageHome -Title 'Состояние' -X 0 -Y 0 -W 920 -H 148
$valState = New-UiLabel -Parent $cardState -Text '…' -X 20 -Y 40 -W 560 -H 36 -Font $script:FontHuge
$script:Ui.ValState = $valState

$lblPreset = New-UiLabel -Parent $cardState -Text 'Пресет' -X 20 -Y 92 -W 60 -H 18 -Color $script:T.Dim -Font $script:FontSmall
$valPreset = New-UiLabel -Parent $cardState -Text '—' -X 86 -Y 91 -W 300 -H 18 -Font $script:FontBold
$script:Ui.ValPreset = $valPreset

$lblProc = New-UiLabel -Parent $cardState -Text 'Процесс' -X 20 -Y 114 -W 60 -H 18 -Color $script:T.Dim -Font $script:FontSmall
$valProcess = New-UiLabel -Parent $cardState -Text '—' -X 86 -Y 113 -W 400 -H 18 -Font $script:FontBold
$script:Ui.ValProcess = $valProcess

$btnReinstall = New-UiButton -Parent $cardState -Text 'Переустановить' -Kind 'secondary' -X 600 -Y 100 -W 148 -H 30
$btnStop      = New-UiButton -Parent $cardState -Text 'Остановить' -Kind 'secondary' -X 756 -Y 100 -W 148 -H 30
$btnRemove    = New-UiButton -Parent $cardState -Text 'Удалить' -Kind 'danger' -X 800 -Y 16 -W 104 -H 22
$btnInstall   = New-UiButton -Parent $cardState -Text 'Установить и запустить' -Kind 'primary' -X 600 -Y 44 -W 304 -H 48
$script:Ui.BtnInstall = $btnInstall
$script:Ui.BtnReinstall = $btnReinstall
$script:Ui.BtnStop = $btnStop
$script:Ui.BtnRemove = $btnRemove

$cardPaths = New-Card -Parent $pageHome -Title 'Где лежит' -X 0 -Y 160 -W 920 -H 96
$pathLabel = New-UiLabel -Parent $cardPaths -Text 'Папка: …' -X 16 -Y 34 -W 916 -H 18 -Color $script:T.Dim -Font $script:FontSmall
$script:Ui.PathLabel = $pathLabel
$binPathLabel = New-UiLabel -Parent $cardPaths -Text 'binPath: …' -X 16 -Y 52 -W 916 -H 18 -Color $script:T.Dim -Font $script:FontSmall
$script:Ui.BinPathLabel = $binPathLabel
$warnLabel = New-UiLabel -Parent $cardPaths -Text '' -X 16 -Y 72 -W 916 -H 18 -Color $script:T.Warn -Font $script:FontSmall
$warnLabel.Visible = $false
$script:Ui.WarnLabel = $warnLabel

$cardPreset = New-Card -Parent $pageHome -Title 'Пресет для установки' -X 0 -Y 268 -W 920 -H 82
# --- выпадающий список пресетов: свой контрол, чтобы текст был по центру и в теме
$ddPreset = New-Object System.Windows.Forms.Panel
$ddPreset.Location = New-Object System.Drawing.Point(16, 38)
$ddPreset.Size = New-Object System.Drawing.Size(360, 34)
$ddPreset.BackColor = [System.Drawing.Color]::Transparent
$ddPreset.Cursor = [System.Windows.Forms.Cursors]::Hand
$ddPreset.Tag = @{ Text = ''; Hot = $false; Open = $false }
$ddPreset.Add_Paint({
    param($s, $e)
    $g = $e.Graphics
    $g.SmoothingMode = 'AntiAlias'
    $g.Clear((Get-PaintBg $s))
    $rect = New-Object System.Drawing.RectangleF(0.5, 0.5, ($s.Width - 1.5), ($s.Height - 1.5))
    $path = New-RoundPath -Rect $rect -Radius 7
    $brush = New-Object System.Drawing.SolidBrush((C $script:T.Card2))
    $g.FillPath($brush, $path)
    $brush.Dispose()
    $borderColor = $script:T.Border
    if ($s.Tag.Hot -or $s.Tag.Open) { $borderColor = $script:T.Accent }
    $pen = New-Object System.Drawing.Pen((C $borderColor), 1)
    $g.DrawPath($pen, $path)
    $pen.Dispose()
    $path.Dispose()

    $text = $s.Tag.Text
    $size = $g.MeasureString($text, $s.Font)
    $ty = [int](($s.Height - $size.Height) / 2)
    if ($ty -lt 0) { $ty = 0 }
    $textBrush = New-Object System.Drawing.SolidBrush((C $script:T.Text))
    $g.DrawString($text, $s.Font, $textBrush, 10, $ty)
    $textBrush.Dispose()

    # стрелка
    $arrowPen = New-Object System.Drawing.Pen((C $script:T.Dim), 1.6)
    $cx = $s.Width - 18
    $cy = [int]($s.Height / 2) - 1
    $g.DrawLine($arrowPen, ($cx - 4), ($cy - 2), $cx, ($cy + 2))
    $g.DrawLine($arrowPen, $cx, ($cy + 2), ($cx + 4), ($cy - 2))
    $arrowPen.Dispose()
})
$ddPreset.Font = $script:FontBold

$menuPreset = New-Object System.Windows.Forms.ContextMenuStrip
$menuPreset.Renderer = New-Object DarkMenuRenderer
$menuPreset.BackColor = C $script:T.Card
$menuPreset.ForeColor = C $script:T.Text
$menuPreset.ShowImageMargin = $false
$menuPreset.Font = $script:FontBase
$script:Ui.MenuPreset = $menuPreset

$ddPreset.Add_Click({
    param($s, $e)
    $menu = $script:Ui.MenuPreset
    if ($menu.Items.Count -eq 0) { return }
    $s.Tag.Open = $true
    $s.Invalidate()
    $menu.Show($s, 0, $s.Height)
})
$menuPreset.Add_Closed({
    $dd = $script:Ui.PresetDropdown
    if ($dd) { $dd.Tag.Open = $false; $dd.Invalidate() }
})
$ddPreset.Add_MouseEnter({ param($s, $e) $s.Tag.Hot = $true; $s.Invalidate() })
$ddPreset.Add_MouseLeave({ param($s, $e) $s.Tag.Hot = $false; $s.Invalidate() })

[void]$cardPreset.Controls.Add($ddPreset)
$script:Ui.PresetDropdown = $ddPreset
$script:Ui.CmbPreset = $ddPreset
$btnDryRun = New-UiButton -Parent $cardPreset -Text 'Проверить' -Kind 'secondary' -X 388 -Y 40 -W 120 -H 30
$btnOpenPresets = New-UiButton -Parent $cardPreset -Text 'Папка пресетов' -Kind 'secondary' -X 518 -Y 40 -W 150 -H 30
$lblPresetHint = New-UiLabel -Parent $cardPreset -Text 'AUTO подходит большинству. Другие пресеты — на вкладке «Пресеты».' -X 690 -Y 46 -W 246 -H 18 -Color $script:T.Dim -Font $script:FontSmall

$cardFilters = New-Card -Parent $pageHome -Title 'Фильтры' -X 0 -Y 362 -W 920 -H 118
$tglIPSet = New-UiToggle -Parent $cardFilters -Text 'IPSet Filter — обход по списку IP (33k записей)' -Checked $false -X 16 -Y 34 -W 420
$script:Ui.TglIPSet = $tglIPSet

$lblGame = New-UiLabel -Parent $cardFilters -Text 'Game Filter' -X 16 -Y 68 -W 90 -H 18 -Color $script:T.Text -Font $script:FontBold
$gameSegs = @{}
$gameDefs = @(
    @{ Key = 'off'; Text = 'Выкл'; W = 66 },
    @{ Key = 'all'; Text = 'TCP и UDP'; W = 108 },
    @{ Key = 'tcp'; Text = 'только TCP'; W = 104 },
    @{ Key = 'udp'; Text = 'только UDP'; W = 104 }
)
$segX = 104
foreach ($d in $gameDefs) {
    $btn = New-UiButton -Parent $cardFilters -Text $d.Text -Kind 'secondary' -X $segX -Y 62 -W $d.W -H 28
    $btn.Tag.GameMode = $d.Key
    $btn.Add_Click({ param($s, $e) Set-UiGameFilterMode -Mode $s.Tag.GameMode })
    $gameSegs[$d.Key] = $btn
    $segX += ($d.W + 6)
}
$script:Ui.GameSegs = $gameSegs

$btnAdvPorts = New-UiButton -Parent $cardFilters -Text 'свои порты' -Kind 'ghost' -X 812 -Y 62 -W 96 -H 28

$script:Ui.PortsRow = New-Object System.Windows.Forms.Panel
$script:Ui.PortsRow.Location = New-Object System.Drawing.Point(0, 0)
$script:Ui.PortsRow.Size = New-Object System.Drawing.Size(920, 0)
$script:Ui.PortsRow.BackColor = [System.Drawing.Color]::Transparent
$script:Ui.PortsRow.Visible = $false
[void]$cardFilters.Controls.Add($script:Ui.PortsRow)

$lblTcp = New-UiLabel -Parent $script:Ui.PortsRow -Text 'порты TCP' -X 104 -Y 0 -W 70 -H 18 -Color $script:T.Dim -Font $script:FontSmall
$inTcp = New-UiInput -Parent $script:Ui.PortsRow -Text '' -X 178 -Y -6 -W 170 -H 28
$lblUdp = New-UiLabel -Parent $script:Ui.PortsRow -Text 'порты UDP' -X 366 -Y 0 -W 70 -H 18 -Color $script:T.Dim -Font $script:FontSmall
$inUdp = New-UiInput -Parent $script:Ui.PortsRow -Text '' -X 440 -Y -6 -W 170 -H 28
$script:Ui.InTcp = $inTcp
$script:Ui.InUdp = $inUdp

$lblFiltersHint = New-UiLabel -Parent $cardFilters -Text 'По умолчанию Game Filter берёт порты 1024–65535: включать и вводить ничего не нужно.' -X 16 -Y 94 -W 780 -H 18 -Color $script:T.Dim -Font $script:FontSmall

# --------------------------------------------------------------- Пресеты
$pagePresets = New-Page 'presets'

$cardList = New-Card -Parent $pagePresets -Title 'Список пресетов' -X 0 -Y 0 -W 320 -H 470
$presetList = New-Object System.Windows.Forms.FlowLayoutPanel
$presetList.Location = New-Object System.Drawing.Point(6, 28)
$presetList.Size = New-Object System.Drawing.Size(308, 434)
$presetList.Anchor = 'Top,Left,Right,Bottom'
$presetList.AutoScroll = $true
$presetList.WrapContents = $false
$presetList.FlowDirection = 'TopDown'
$presetList.BackColor = [System.Drawing.Color]::Transparent
$presetList.Padding = New-Object System.Windows.Forms.Padding(0)
[void]$cardList.Controls.Add($presetList)
$script:Ui.PresetList = $presetList
$script:Ui.PresetScroll = $presetList
$cardDetails = New-Card -Parent $pagePresets -Title 'Выбранный пресет' -X 336 -Y 0 -W 584 -H 470
$presetDetails = New-Object System.Windows.Forms.TextBox
$presetDetails.Multiline = $true
$presetDetails.ReadOnly = $true
$presetDetails.ScrollBars = 'Both'
$presetDetails.WordWrap = $false
$presetDetails.BorderStyle = 'None'
$presetDetails.BackColor = C $script:T.Side
$presetDetails.ForeColor = C $script:T.Text
$presetDetails.Font = $script:FontMono
$presetDetails.Location = New-Object System.Drawing.Point(16, 34)
$presetDetails.Size = New-Object System.Drawing.Size(552, 374)
$presetDetails.Anchor = 'Top,Left,Right,Bottom'
[void]$cardDetails.Controls.Add($presetDetails)
$script:Ui.PresetDetails = $presetDetails

$btnApplyPreset = New-UiButton -Parent $cardDetails -Text 'Применить' -Kind 'primary' -X 16 -Y 424 -W 150 -H 34
$btnOpenPreset  = New-UiButton -Parent $cardDetails -Text 'Открыть файл' -Kind 'ghost' -X 336 -Y 424 -W 110 -H 34
$btnRunTest     = New-UiButton -Parent $cardDetails -Text 'Тест HTTPS' -Kind 'secondary' -X 176 -Y 424 -W 150 -H 34
$script:Ui.BtnRunTest = $btnRunTest
$lblTestHint = New-UiLabel -Parent $cardDetails -Text 'Тест HTTPS поднимает выбранный пресет и проверяет YouTube, Discord, Google. Служба на время теста останавливается.' -X 16 -Y 398 -W 552 -H 18 -Color $script:T.Dim -Font $script:FontSmall

<#
  Проверка пресетов «в бою»: поднимает winws2 и делает HTTPS-запросы.
  На время теста служба останавливается и потом возвращается.
#>
function Start-UiPresetLiveTest {
    param([string]$Which = 'selected')

    if ($script:Ui.LiveTestProcess -and -not $script:Ui.LiveTestProcess.HasExited) {
        Show-UiError 'Проверка уже идёт. Дождитесь окончания.'
        return
    }

    $scriptFile = Join-Path (Split-Path -Parent $PSScriptRoot) 'tools\test-presets.ps1'
    if (-not (Test-Path -LiteralPath $scriptFile)) { $scriptFile = Join-Path (Get-EasyRoot) '..\tools\test-presets.ps1' }
    if (-not (Test-Path -LiteralPath $scriptFile)) {
        Show-UiError ('Не найден tools\test-presets.ps1.' + [Environment]::NewLine + 'Проверка в работе доступна в сборке с папкой tools.')
        return
    }

    $presets = @($script:Ui.SelectedPreset)
    $msg = 'Проверить пресет "' + $script:Ui.SelectedPreset + '"?' + [Environment]::NewLine + [Environment]::NewLine + 'Служба будет остановлена на время проверки и потом запущена снова. Запросы идут в интернет (youtube, discord, google).'
    if (-not (Confirm-Ui $msg)) { return }

    Write-EasyLog '=== Проверка пресетов в работе ===' 'HEAD'
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = 'powershell.exe'
    $psi.Arguments = '-NoProfile -ExecutionPolicy Bypass -File "' + $scriptFile + '" -Root "' + (Get-EasyRoot) + '" -Presets ' + (($presets | Where-Object { $_ -ne '' }) -join ',')
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $psi.WorkingDirectory = (Get-EasyRoot)

    $proc = New-Object System.Diagnostics.Process
    $proc.StartInfo = $psi
    $proc.EnableRaisingEvents = $true
    $script:Ui.LiveTestProcess = $proc

    $proc.add_OutputDataReceived({
        param($sender, $e)
        if (-not $e.Data) { return }
        $line = [string]$e.Data
        if ($line.StartsWith('RESULT|')) {
            $parts = $line.Split('|')
            $mark = 'нет'
            if ($parts[5] -eq 'ok') { $mark = 'OK ' }
            $script:LogQueue.Enqueue('    ' + $parts[1].PadRight(18) + ' ' + $parts[2].PadRight(9) + ' ' + $mark + ' код ' + $parts[3] + ', ' + $parts[4] + ' с')
        } elseif ($line.StartsWith('PRESET|')) {
            $parts = $line.Split('|')
            if ($parts[2] -eq 'start') { $script:LogQueue.Enqueue('  пресет ' + $parts[1] + ' ...') }
            elseif ($parts.Count -ge 4) { $script:LogQueue.Enqueue('  пресет ' + $parts[1] + ': ' + $parts[2] + ' ' + $parts[3]) }
        } elseif ($line.StartsWith('SUMMARY|')) {
            if ($line -ne 'SUMMARY|start') { $script:LogQueue.Enqueue('  итог: ' + $line.Substring(8).Replace('|', '  ')) }
        } elseif (-not $line.StartsWith('DONE')) {
            $script:LogQueue.Enqueue('  ' + $line)
        }
    })
    $proc.add_Exited({
        $script:LogQueue.Enqueue('Проверка пресетов завершена.')
        $script:Ui.LiveTestProcess = $null
        try { Set-UiButtonEnabled -Button $script:Ui.BtnRunTest -Enabled $true } catch { }
        Update-UiStatus
    })

    Set-UiButtonEnabled -Button $script:Ui.BtnRunTest -Enabled $false
    try {
        [void]$proc.Start()
        $proc.BeginOutputReadLine()
        $proc.BeginErrorReadLine()
    } catch {
        Set-UiButtonEnabled -Button $script:Ui.BtnRunTest -Enabled $true
        Show-UiError ('Не удалось запустить проверку: ' + $_.Exception.Message)
    }
}

# --------------------------------------------------------------- Списки
$pageLists = New-Page 'lists'
$script:ListTab = 'list-general-user.txt'

$cardSeg = New-Card -Parent $pageLists -Title 'Мои списки' -X 0 -Y 0 -W 920 -H 72
$segButtons = @{}
$segDefs = @(
    @{ Key = 'list-general-user.txt';  Text = 'Обход' },
    @{ Key = 'list-exclude-user.txt';  Text = 'Исключения' },
    @{ Key = 'ipset-exclude-user.txt'; Text = 'Исключения IP' },
    @{ Key = 'base';                   Text = 'Базовые списки' }
)
$segX = 16
foreach ($d in $segDefs) {
    $btn = New-UiButton -Parent $cardSeg -Text $d.Text -Kind 'secondary' -X $segX -Y 34 -W 150 -H 30
    $btn.Tag.Key = $d.Key
    $btn.Add_Click({
        param($s, $e)
        $script:ListTab = $s.Tag.Key
        Select-UiListTab
    })
    $segButtons[$d.Key] = $btn
    $segX += 158
}
$script:Ui.SegButtons = $segButtons

$listHost = New-Object System.Windows.Forms.Panel
$listHost.Location = New-Object System.Drawing.Point(0, 80)
$listHost.Size = New-Object System.Drawing.Size(930, 470)
$listHost.BackColor = [System.Drawing.Color]::Transparent
$listHost.Anchor = 'Top,Left,Right,Bottom'
[void]$pageLists.Controls.Add($listHost)

function New-UiListEditor {
    param($Parent, [string]$File, [string]$Kind, [string]$Hint, [string[]]$BaseFiles, [string]$Action = 'add')

    $card = New-Card -Parent $Parent -Title 'Редактор списка' -X 0 -Y 0 -W 920 -H 392
    $card.Visible = $false

    $hintLabel = New-UiLabel -Parent $card -Text $Hint -X 16 -Y 28 -W 550 -H 18 -Color $script:T.Dim -Font $script:FontSmall

    # --- мой список (слева): редактируемые строки прямо в таблице
    $wrap = New-Object System.Windows.Forms.Panel
    $wrap.Location = New-Object System.Drawing.Point(12, 52)
    $wrap.Size = New-Object System.Drawing.Size(556, 268)
    $wrap.BackColor = [System.Drawing.Color]::Transparent
    $wrap.Add_Paint({
        param($s, $e)
        $g = $e.Graphics
        $g.SmoothingMode = 'AntiAlias'
        $g.Clear((Get-PaintBg $s))
        $rect = New-Object System.Drawing.RectangleF(0.5, 0.5, ($s.Width - 1.5), ($s.Height - 1.5))
        $path = New-RoundPath -Rect $rect -Radius 8
        $brush = New-Object System.Drawing.SolidBrush((C $script:T.Side))
        $g.FillPath($brush, $path); $brush.Dispose()
        $pen = New-Object System.Drawing.Pen((C $script:T.Border), 1)
        $g.DrawPath($pen, $path); $pen.Dispose(); $path.Dispose()
    })
    [void]$card.Controls.Add($wrap)

    $gridTitle = 'Домены (Enter — сохранить строку, Del — удалить выбранные)'
    if ($Kind -eq 'ipset') { $gridTitle = 'IP / подсети (Enter — сохранить строку, Del — удалить выбранные)' }
    $grid = New-UiListGrid -Parent $wrap -X 8 -Y 8 -W 540 -H 252 -Title $gridTitle
    $grid.Tag = @{ File = $File }

    $mineTitle = 'Мой список (работает вместе со списком сборки)'
    $lblMine = New-UiLabel -Parent $card -Text $mineTitle -X 12 -Y 322 -W 300 -H 18 -Color $script:T.Dim -Font $script:FontSmall
    $counter = New-UiLabel -Parent $card -Text 'записей: 0' -X 12 -Y 340 -W 290 -H 18 -Color $script:T.Dim -Font $script:FontSmall

    $btnAddRow = New-UiButton -Parent $card -Text 'Новая строка' -Kind 'ghost' -X 292 -Y 324 -W 100 -H 24
    $btnDelRow = New-UiButton -Parent $card -Text 'Удалить' -Kind 'ghost' -X 396 -Y 324 -W 70 -H 24
    $btnAddRow.Tag.File = $File
    $btnDelRow.Tag.File = $File

    # --- список из сборки (справа): то, что уже работает
    $baseTitle = 'Список сборки (включён всегда)'
    if ($Action -eq 'exclude') { $baseTitle = 'Сборка: выберите, что исключить' }
    $baseLabel = New-UiLabel -Parent $card -Text $baseTitle -X 584 -Y 28 -W 320 -H 18 -Color $script:T.Text -Font $script:FontSmall
    $search = New-UiInput -Parent $card -Text '' -X 582 -Y 50 -W 326 -H 28
    $search.Tag = @{ File = $File }

    $baseList = New-Object System.Windows.Forms.ListBox
    $baseList.Location = New-Object System.Drawing.Point(582, 86)
    $baseList.Size = New-Object System.Drawing.Size(326, 196)
    $baseList.BackColor = C $script:T.Side
    $baseList.ForeColor = C $script:T.Text
    $baseList.BorderStyle = 'FixedSingle'
    $baseList.SelectionMode = 'MultiExtended'
    $baseList.IntegralHeight = $false
    $baseList.Font = $script:FontBase
    $baseList.Tag = @{ File = $File }
    [void]$card.Controls.Add($baseList)

    $baseAll = New-Object System.Collections.Generic.List[string]
    $seenBase = @{}
    foreach ($bf in @($BaseFiles)) {
        $basePath = Join-Path (Join-Path (Get-EasyRoot) 'lists') $bf
        if (-not (Test-Path -LiteralPath $basePath)) { continue }
        foreach ($line in [IO.File]::ReadAllLines($basePath, [Text.Encoding]::UTF8)) {
            $v = $line.Trim()
            if ($v -eq '' -or $v.StartsWith('#')) { continue }
            $key = $v.ToLowerInvariant()
            if ($seenBase.ContainsKey($key)) { continue }
            $seenBase[$key] = $true
            $baseAll.Add($v)
        }
    }
    if ($baseAll.Count -gt 0) { $baseAll.Sort() }

    $initial = Read-UiListData $File
    Set-UiGridValues -Grid $grid -Values $initial.Values.ToArray()

    $addText = 'Добавить в мой список'
    if ($Action -eq 'exclude') { $addText = 'Исключить выбранные' }
    $bAddBase = New-UiButton -Parent $card -Text $addText -Kind 'secondary' -X 582 -Y 288 -W 326 -H 30
    $bAddBase.Tag.File = $File

    $script:ListEditors[$File] = @{
        Card = $card; Grid = $grid; Counter = $counter; Kind = $Kind; Comments = $initial.Comments
        Search = $search; BaseList = $baseList; BaseAll = $baseAll
    }
    Update-UiListCounter $File

    # Заполняем список сборки (с учётом поиска).
    $baseList.BeginUpdate()
    $baseList.Items.Clear()
    $nBase = 0
    foreach ($d in $baseAll) {
        [void]$baseList.Items.Add($d)
        $nBase++
        if ($nBase -ge 2000) { break }
    }
    $baseList.EndUpdate()

    $search.Add_TextChanged({
        param($s, $e)
        $file = [string]$s.Tag.File
        $ed = $script:ListEditors[$file]
        if (-not $ed) { return }
        $query = $s.Text.Trim()
        $list = $ed.BaseList
        $list.BeginUpdate()
        $list.Items.Clear()
        $n = 0
        foreach ($d in $ed.BaseAll) {
            if ($query -ne '' -and -not $d.ToLowerInvariant().Contains($query.ToLowerInvariant())) { continue }
            [void]$list.Items.Add($d)
            $n++
            if ($n -ge 2000) { break }
        }
        $list.EndUpdate()
    })

    $bAddBase.Add_Click({
        param($s, $e)
        $file = [string]$s.Tag.File
        $ed = $script:ListEditors[$file]
        if (-not $ed) { return }
        $picked = @($ed.BaseList.SelectedItems)
        if ($picked.Count -eq 0) { Write-EasyLog 'Выберите элементы в правом списке.' 'WARN'; return }
        Add-UiListItems -File $file -Items $picked
    })
    $baseList.Add_DoubleClick({
        param($s, $e)
        if ($null -ne $s.SelectedItem) {
            Add-UiListItems -File ([string]$s.Tag.File) -Items @([string]$s.SelectedItem)
        }
    })

    $bSave   = New-UiButton -Parent $card -Text 'Сохранить' -Kind 'primary' -X 470 -Y 330 -W 140 -H 32
    $bRevert = New-UiButton -Parent $card -Text 'Отменить' -Kind 'secondary' -X 620 -Y 330 -W 120 -H 32
    $bImport = New-UiButton -Parent $card -Text 'Импорт' -Kind 'ghost' -X 748 -Y 330 -W 80 -H 32
    $bExport = New-UiButton -Parent $card -Text 'Экспорт' -Kind 'ghost' -X 834 -Y 330 -W 84 -H 32
    $bSave.Tag.File = $File
    $bRevert.Tag.File = $File
    $bImport.Tag.File = $File
    $bExport.Tag.File = $File

    $btnAddRow.Add_Click({
        param($s, $e)
        $ed = $script:ListEditors[[string]$s.Tag.File]
        if (-not $ed) { return }
        $g = $ed.Grid
        if ($g.Rows.Count -eq 0) { return }
        $ri = $g.Rows.Count - 1
        if (-not $g.Rows[$ri].IsNewRow) {
            $g.AllowUserToAddRows = $false
            [void]$g.Rows.Add('')
            $g.AllowUserToAddRows = $true
            $ri = $g.Rows.Count - 2
        }
        $g.CurrentCell = $g.Rows[$ri].Cells[0]
        [void]$g.BeginEdit($true)
    })
    $btnDelRow.Add_Click({
        param($s, $e)
        $file = [string]$s.Tag.File
        $ed = $script:ListEditors[$file]
        if (-not $ed) { return }
        $g = $ed.Grid
        $removed = 0
        for ($ri = $g.Rows.Count - 1; $ri -ge 0; $ri--) {
            $row = $g.Rows[$ri]
            if ($row.IsNewRow) { continue }
            if ($row.Selected) { $g.Rows.RemoveAt($ri); $removed++ }
        }
        if ($removed -gt 0) { Update-UiListCounter $file }
        else { Write-EasyLog 'Выберите строки для удаления.' 'INFO' }
    })

    $grid.Add_CellValueChanged({ param($s, $e) Update-UiListCounter ([string]$s.Tag.File) })
    $grid.Add_RowsRemoved({ param($s, $e) Update-UiListCounter ([string]$s.Tag.File) })
    $grid.Add_KeyDown({
        param($s, $e)
        if ($e.Control -and $e.KeyCode -eq [System.Windows.Forms.Keys]::V) {
            try {
                $txt = [System.Windows.Forms.Clipboard]::GetText()
                if ($null -ne $txt -and ($txt.Contains("`r") -or $txt.Contains("`n"))) {
                    $e.Handled = $true
                    $file = [string]$s.Tag.File
                    $ed = $script:ListEditors[$file]
                    if (-not $ed) { return }
                    $vals = New-Object System.Collections.Generic.List[string]
                    foreach ($x in @(Get-UiGridValues $ed.Grid)) { $vals.Add([string]$x) }
                    $added = 0
                    foreach ($line in ($txt -split "\r?\n")) {
                        $v = $line.Trim()
                        if ($v -eq '' -or $v.StartsWith('#')) { continue }
                        $vals.Add($v)
                        $added++
                    }
                    Set-UiGridValues -Grid $ed.Grid -Values $vals.ToArray()
                    Update-UiListCounter $file
                    Write-EasyLog ('Вставлено строк из буфера: ' + $added + '. Не забудьте «Сохранить».') 'INFO'
                }
            } catch { }
        }
    })

    $bSave.Add_Click({
        param($s, $e)
        $file = [string]$s.Tag.File
        $ed = $script:ListEditors[$file]
        if (-not $ed) { return }
        $text = Get-UiListEditorText $ed
        $m = Measure-UiList -Text $text -Kind $ed.Kind
        if ($m.Bad -gt 0) {
            $what = 'домен'
            if ($ed.Kind -eq 'ipset') { $what = 'IP/подсеть' }
            $msg = 'В списке ' + $m.Bad + ' строк, не похожих на ' + $what + '.' + [Environment]::NewLine + 'Сохранить как есть?'
            if (-not (Confirm-Ui $msg)) { return }
        }
        try {
            Save-UiListText -File $file -Text $text
            Write-EasyLog ('Список ' + $file + ' сохранён (' + $m.Count + ' записей). Резервная копия: ' + $file + '.bak') 'OK'
            Update-UiListCounter $file
        } catch {
            Show-UiError ('Не удалось сохранить: ' + $_.Exception.Message)
        }
    })
    $bRevert.Add_Click({
        param($s, $e)
        $file = [string]$s.Tag.File
        $ed = $script:ListEditors[$file]
        if (-not $ed) { return }
        $data = Read-UiListData $file
        $ed.Comments = $data.Comments
        Set-UiGridValues -Grid $ed.Grid -Values $data.Values.ToArray()
        Update-UiListCounter $file
        Write-EasyLog ('Правки списка ' + $file + ' отменены.') 'INFO'
    })
    $bImport.Add_Click({
        param($s, $e)
        $file = [string]$s.Tag.File
        $dlg = New-Object System.Windows.Forms.OpenFileDialog
        $dlg.Filter = 'Текст (*.txt)|*.txt|Все файлы (*.*)|*.*'
        $dlg.Title = 'Импорт списка'
        if ($dlg.ShowDialog() -ne 'OK') { return }
        try {
            $ed = $script:ListEditors[$file]
            $vals = New-Object System.Collections.Generic.List[string]
            foreach ($x in @(Get-UiGridValues $ed.Grid)) { $vals.Add([string]$x) }
            $added = 0
            foreach ($line in [IO.File]::ReadAllLines($dlg.FileName, [Text.Encoding]::UTF8)) {
                $v = $line.Trim()
                if ($v -eq '' -or $v.StartsWith('#')) { continue }
                $vals.Add($v)
                $added++
            }
            Set-UiGridValues -Grid $ed.Grid -Values $vals.ToArray()
            Update-UiListCounter $file
            Write-EasyLog ('Импортировано строк: ' + $added + ' из ' + $dlg.FileName + ' — не забудьте «Сохранить».') 'INFO'
        } catch { Show-UiError ('Импорт не удался: ' + $_.Exception.Message) }
    })
    $bExport.Add_Click({
        param($s, $e)
        $file = [string]$s.Tag.File
        $dlg = New-Object System.Windows.Forms.SaveFileDialog
        $dlg.Filter = 'Текст (*.txt)|*.txt'
        $dlg.FileName = $file
        if ($dlg.ShowDialog() -ne 'OK') { return }
        try {
            $ed = $script:ListEditors[$file]
            $outText = Get-UiListEditorText $ed
            if ($outText.Length -gt 0 -and -not $outText.EndsWith("`n")) { $outText += "`n" }
            [IO.File]::WriteAllText($dlg.FileName, ($outText -replace "`n", "`r`n"), (New-Object System.Text.UTF8Encoding($false)))
            Write-EasyLog ('Список экспортирован: ' + $dlg.FileName) 'OK'
        } catch { Show-UiError ('Экспорт не удался: ' + $_.Exception.Message) }
    })

    return $card
}

$cardGeneral = New-UiListEditor -Parent $listHost -File 'list-general-user.txt' -Kind 'domains' -BaseFiles @('list-general.txt', 'list-youtube.txt', 'list-google.txt') -Action 'add' -Hint 'Вводите домены прямо в строки списка. Enter — сохранить строку, Del — удалить выбранные.'
$cardExclude = New-UiListEditor -Parent $listHost -File 'list-exclude-user.txt' -Kind 'domains' -BaseFiles @('list-general.txt', 'list-youtube.txt', 'list-google.txt') -Action 'exclude' -Hint 'Этим доменам обход НЕ нужен (банки, госуслуги). Вводите прямо в строки списка.'
$cardIpExclude = New-UiListEditor -Parent $listHost -File 'ipset-exclude-user.txt' -Kind 'ipset' -BaseFiles @('ipset-all.txt') -Action 'exclude' -Hint 'IP и подсети, которые не трогать: 1.2.3.4 или 10.0.0.0/8. Вводите прямо в строки списка.'

$cardBase = New-Card -Parent $listHost -Title 'Базовые списки (только чтение)' -X 0 -Y 0 -W 920 -H 392
$cardBase.Visible = $false
$cmbBase = New-Object System.Windows.Forms.ComboBox
$cmbBase.DropDownStyle = 'DropDownList'
$cmbBase.FlatStyle = 'Flat'
$cmbBase.BackColor = C $script:T.Card2
$cmbBase.ForeColor = C $script:T.Text
$cmbBase.Location = New-Object System.Drawing.Point(16, 38)
$cmbBase.Size = New-Object System.Drawing.Size(240, 24)
[void]$cardBase.Controls.Add($cmbBase)
$btnBaseOpen = New-UiButton -Parent $cardBase -Text 'Открыть' -Kind 'secondary' -X 266 -Y 34 -W 100 -H 30
$btnBaseUpdate = New-UiButton -Parent $cardBase -Text 'Обновить ipset из сети' -Kind 'ghost' -X 376 -Y 34 -W 200 -H 30

$baseBox = New-Object System.Windows.Forms.TextBox
$baseBox.Multiline = $true
$baseBox.ReadOnly = $true
$baseBox.ScrollBars = 'Both'
$baseBox.WordWrap = $false
$baseBox.BorderStyle = 'None'
$baseBox.BackColor = C $script:T.Side
$baseBox.ForeColor = C $script:T.Dim
$baseBox.Font = $script:FontMono
$baseBox.Location = New-Object System.Drawing.Point(16, 76)
$baseBox.Size = New-Object System.Drawing.Size(888, 300)
$baseBox.Anchor = 'Top,Left,Right,Bottom'
[void]$cardBase.Controls.Add($baseBox)

$script:Ui.ListCards = @{
    'list-general-user.txt'  = $cardGeneral
    'list-exclude-user.txt'  = $cardExclude
    'ipset-exclude-user.txt' = $cardIpExclude
    'base'                   = $cardBase
}

# --------------------------------------------------------------- Настройки
$pageSettings = New-Page 'settings'

$cardAbout = New-Card -Parent $pageSettings -Title 'Программа' -X 0 -Y 0 -W 448 -H 168
$lblFolder = New-UiLabel -Parent $cardAbout -Text 'Папка: …' -X 16 -Y 38 -W 424 -H 34 -Color $script:T.Dim -Font $script:FontSmall
$script:Ui.FolderLabel = $lblFolder
$lblVers = New-UiLabel -Parent $cardAbout -Text '…' -X 16 -Y 78 -W 424 -H 18 -Color $script:T.Dim -Font $script:FontSmall
$script:Ui.VersLabel = $lblVers
$btnOpenFolder = New-UiButton -Parent $cardAbout -Text 'Открыть папку' -Kind 'secondary' -X 16 -Y 106 -W 150 -H 32
$btnCheckRuntime = New-UiButton -Parent $cardAbout -Text 'Проверить файлы' -Kind 'ghost' -X 176 -Y 106 -W 160 -H 32
$btnReinstallFiles = New-UiButton -Parent $cardAbout -Text 'Переустановить файлы' -Kind 'ghost' -X 16 -Y 138 -W 200 -H 26

$cardService = New-Card -Parent $pageSettings -Title 'Служба' -X 468 -Y 0 -W 448 -H 168
$lblSvc = New-UiLabel -Parent $cardService -Text '…' -X 16 -Y 36 -W 424 -H 90 -Color $script:T.Dim -Font $script:FontSmall
$script:Ui.SvcLabel = $lblSvc
$btnOpenServices = New-UiButton -Parent $cardService -Text 'Службы Windows' -Kind 'secondary' -X 16 -Y 122 -W 170 -H 32

$cardLogs = New-Card -Parent $pageSettings -Title 'Логи и отчёты' -X 0 -Y 184 -W 920 -H 120
$btnOpenLogs = New-UiButton -Parent $cardLogs -Text 'Папка логов' -Kind 'secondary' -X 16 -Y 38 -W 150 -H 32
$btnMakeReport = New-UiButton -Parent $cardLogs -Text 'Собрать отчёт' -Kind 'primary' -X 176 -Y 38 -W 160 -H 32
$btnClearLogFile = New-UiButton -Parent $cardLogs -Text 'Очистить файл журнала' -Kind 'ghost' -X 346 -Y 38 -W 210 -H 32

$cardData = New-Card -Parent $pageSettings -Title 'Данные' -X 0 -Y 320 -W 920 -H 120
$lblData = New-UiLabel -Parent $cardData -Text 'Ваши списки и настройки хранятся в папке программы:' -X 16 -Y 38 -W 700 -H 18 -Color $script:T.Dim -Font $script:FontSmall
$lblDataPath = New-UiLabel -Parent $cardData -Text '…' -X 16 -Y 60 -W 880 -H 18 -Color $script:T.Text -Font $script:FontSmall
$script:Ui.DataPathLabel = $lblDataPath
$lblDataHint = New-UiLabel -Parent $cardData -Text 'При обновлении программы файлы *-user.txt и настройки переносятся автоматически.' -X 16 -Y 84 -W 600 -H 18 -Color $script:T.Dim -Font $script:FontSmall
$btnUninstall = New-UiButton -Parent $cardData -Text 'Удалить программу' -Kind 'danger' -X 724 -Y 40 -W 180 -H 30
$script:Ui.BtnUninstall = $btnUninstall

# --------------------------------------------------------------- Диагностика
$pageDiag = New-Page 'diag'
$cardDiag = New-Card -Parent $pageDiag -Title 'Проверка системы' -X 0 -Y 0 -W 920 -H 470
$btnDiagRun = New-UiButton -Parent $cardDiag -Text 'Проверить' -Kind 'primary' -X 16 -Y 32 -W 130 -H 34
$btnDiagOrphans = New-UiButton -Parent $cardDiag -Text 'Убить осиротевшие winws2' -Kind 'secondary' -X 156 -Y 32 -W 230 -H 34
$btnDiagReport = New-UiButton -Parent $cardDiag -Text 'Сохранить отчёт' -Kind 'ghost' -X 396 -Y 32 -W 160 -H 34

$diagBox = New-Object System.Windows.Forms.TextBox
$diagBox.Multiline = $true
$diagBox.ReadOnly = $true
$diagBox.ScrollBars = 'Both'
$diagBox.WordWrap = $false
$diagBox.BorderStyle = 'None'
$diagBox.BackColor = C $script:T.Side
$diagBox.ForeColor = C $script:T.Text
$diagBox.Font = $script:FontMono
$diagBox.Location = New-Object System.Drawing.Point(16, 78)
$diagBox.Size = New-Object System.Drawing.Size(888, 374)
$diagBox.Anchor = 'Top,Left,Right,Bottom'
[void]$cardDiag.Controls.Add($diagBox)
$script:Ui.DiagBox = $diagBox

# --------------------------------------------------------------- О программе
$pageAbout = New-Page 'about'
$cardAbout2 = New-Card -Parent $pageAbout -Title 'О программе' -X 0 -Y 0 -W 920 -H 470
$aboutBox = New-Object System.Windows.Forms.TextBox
$aboutBox.Multiline = $true
$aboutBox.ReadOnly = $true
$aboutBox.ScrollBars = 'Vertical'
$aboutBox.BorderStyle = 'None'
$aboutBox.BackColor = C $script:T.Card
$aboutBox.ForeColor = C $script:T.Text
$aboutBox.Font = $script:FontBase
$aboutBox.Location = New-Object System.Drawing.Point(16, 36)
$aboutBox.Size = New-Object System.Drawing.Size(888, 414)
$aboutBox.Anchor = 'Top,Left,Right,Bottom'
$aboutBox.Text = @"
Zapret2 Easy  v$($version['easy'])
Движок zapret2 (bol-van)  v$($version['engine'])

Один EXE: внутри движок zapret2, пресеты, списки и это окно.

Что внутри:
  bin\      winws2.exe, WinDivert, cygwin
  presets\  готовые пресеты (AUTO по умолчанию)
  lists\    домены и IP; файлы *-user.txt — ваши, они не обновляются
  fake\     поддельные пакеты для desync
  lua\      скрипты zapret2
  core\     скрипты приложения (PowerShell)

Куда распаковывается: %LOCALAPPDATA%\Zapret2Easy\app
Служба ставится из этой папки и запускается при старте Windows.
При обновлении программы ваши списки и настройки сохраняются.

Права: нужен администратор (служба и драйвер WinDivert).
Сеть используется только при явном обновлении списков и проверке обновлений.
Телеметрии нет.

Сторонние компоненты и лицензии — THIRD_PARTY_NOTICES.md.
"@
[void]$cardAbout2.Controls.Add($aboutBox)

# ===========================================================================
#  Навигация
# ===========================================================================
$navDefs = @(
    @{ Key = 'home';     Text = 'Главная' },
    @{ Key = 'presets';  Text = 'Пресеты' },
    @{ Key = 'lists';    Text = 'Списки' },
    @{ Key = 'settings'; Text = 'Настройки' },
    @{ Key = 'diag';     Text = 'Диагностика' },
    @{ Key = 'about';    Text = 'О программе' }
)
$navButtons = @{}
$navY = 12
foreach ($d in $navDefs) {
    $btn = New-UiNav -Parent $sidebar -Text $d.Text -X 12 -Y $navY -W 188 -H 42
    $btn.Tag.Key = $d.Key
    $btn.Add_Click({ param($s, $e) Show-UiPage -Key $s.Tag.Key })
    $navButtons[$d.Key] = $btn
    $navY += 46
}
$btnUpdateCheck = New-UiButton -Parent $sidebar -Text 'Проверить обновления' -Kind 'ghost' -X 12 -Y 560 -W 188 -H 32
$lblSideVer = New-UiLabel -Parent $sidebar -Text ('v' + $version['easy'] + '  ·  zapret2 ' + $version['engine']) -X 14 -Y 598 -W 190 -H 18 -Color $script:T.Dim -Font $script:FontSmall

$script:Ui.NavButtons = $navButtons
$script:CurrentPage = ''

function Show-UiPage {
    param([string]$Key)
    $script:CurrentPage = $Key
    foreach ($k in $script:Pages.Keys) {
        $script:Pages[$k].Visible = ($k -eq $Key)
    }
    foreach ($k in $script:Ui.NavButtons.Keys) {
        $script:Ui.NavButtons[$k].Tag.Active = ($k -eq $Key)
        $script:Ui.NavButtons[$k].Invalidate()
    }
    switch ($Key) {
        'presets' { Select-UiPreset -Name $script:Ui.SelectedPreset -Silent }
        'lists'   { Select-UiListTab }
        'settings' { Update-UiSettings }
        'diag'    { }
    }
}

function Select-UiListTab {
    $key = $script:ListTab
    foreach ($k in $script:Ui.ListCards.Keys) {
        $script:Ui.ListCards[$k].Visible = ($k -eq $key)
    }
    foreach ($k in $script:Ui.SegButtons.Keys) {
        $btn = $script:Ui.SegButtons[$k]
        if ($k -eq $key) { $btn.Tag.Kind = 'primary' } else { $btn.Tag.Kind = 'secondary' }
        $btn.Invalidate()
    }
}

function Update-UiSettings {
    $u = $script:Ui
    $u.FolderLabel.Text = 'Папка: ' + (Get-EasyRoot)
    $v = Get-EasyVersionInfo
    $u.VersLabel.Text = 'Версия: ' + $v['easy'] + ' · движок zapret2: ' + $v['engine']
    $u.DataPathLabel.Text = (Get-EasyRoot)
    $u.SvcLabel.Text = @(
        ('Имя: ' + (Get-EasyServiceName)),
        ('Состояние: ' + (Get-EasyServiceStateText)),
        'Запуск: автоматически, от имени LocalSystem'
    ) -join [Environment]::NewLine
}

# ===========================================================================
#  Обработчики
# ===========================================================================
$btnInstall.Add_Click({
    $preset = [string]$script:Ui.SelectedPreset
    if ($preset -eq '') { Show-UiError 'Выберите пресет.'; return }
    Invoke-UiBusy {
        Write-EasyLog ('Установка: пресет ' + $preset) 'HEAD'
        try { [void](Install-EasyService -Preset $preset) }
        catch { Write-EasyLog ('Установка не удалась: ' + $_.Exception.Message) 'ERR' }
    }
    try { Refresh-UiPresets } catch { }
    Update-UiStatus
})

$btnReinstall.Add_Click({
    $preset = [string]$script:Ui.SelectedPreset
    if ($preset -eq '') { Show-UiError 'Выберите пресет.'; return }
    Invoke-UiBusy {
        Write-EasyLog ('Переустановка: пресет ' + $preset) 'HEAD'
        try { [void](Install-EasyService -Preset $preset) }
        catch { Write-EasyLog ('Переустановка не удалась: ' + $_.Exception.Message) 'ERR' }
    }
    Update-UiStatus
})

$btnStop.Add_Click({ Invoke-UiBusy { [void](Stop-EasyService) }; Update-UiStatus })
$btnRemove.Add_Click({
    if (-not (Confirm-Ui 'Удалить службу Zapret2 Easy? Обход перестанет работать.')) { return }
    $withDriver = Confirm-Ui 'Удалить ещё и драйвер WinDivert? Он общий с другими инструментами (обычно не нужно).'
    Invoke-UiBusy { [void](Remove-EasyService -WithDriver:$withDriver) }
    Update-UiStatus
})
$btnDryRun.Add_Click({ Invoke-UiPresetDryRun -Name ([string]$script:Ui.SelectedPreset) })
$btnOpenPresets.Add_Click({ Start-Process -FilePath 'explorer.exe' -ArgumentList @((Join-Path (Get-EasyRoot) 'presets')) })

# --- фильтры: применяются сразу, к службе — после переустановки пресета
$tglIPSet.Add_Click({
    Invoke-UiBusy {
        Set-EasyIPSetFilter -Enabled ([bool]$script:Ui.TglIPSet.Tag.Checked)
        Write-EasyLog 'Чтобы применить к работающей службе — нажмите «Переустановить».' 'WARN'
    }
    Update-UiStatus
})

$btnAdvPorts.Add_Click({
    $row = $script:Ui.PortsRow
    $row.Visible = -not $row.Visible
    if ($row.Visible) {
        $row.Top = 92
        $row.Height = 34
        $cardFilters.Height = 154
        $lblFiltersHint.Visible = $false
        $btnAdvPorts.Tag.Text = 'скрыть порты'
    } else {
        $row.Height = 0
        $cardFilters.Height = 118
        $lblFiltersHint.Visible = $true
        $btnAdvPorts.Tag.Text = 'свои порты'
    }
    $btnAdvPorts.Invalidate()
    $cardFilters.Invalidate()
})

$btnApplyPorts = New-UiButton -Parent $script:Ui.PortsRow -Text 'Применить' -Kind 'secondary' -X 626 -Y -6 -W 120 -H 28
$btnApplyPorts.Add_Click({
    $tcp = $script:Ui.InTcp.Text.Trim()
    $udp = $script:Ui.InUdp.Text.Trim()
    foreach ($v in @(@{ n = 'TCP'; v = $tcp }, @{ n = 'UDP'; v = $udp })) {
        if ($v.v -ne '' -and $v.v -notmatch '^\d+([\-,]\d+)*$') {
            Show-UiError ('Некорректный список портов ' + $v.n + ': ' + $v.v)
            return
        }
    }
    Invoke-UiBusy {
        $mode = Get-EasyGameFilterMode
        if ($mode -eq 'off') { $mode = 'all' }
        Set-EasyGameFilterMode -Mode $mode -TcpPorts $tcp -UdpPorts $udp
        Write-EasyLog 'Порты сохранены. Чтобы применить к службе — «Переустановить».' 'WARN'
    }
    Update-UiStatus
})

$btnApplyPreset.Add_Click({ Invoke-UiApplyPreset -Name $script:Ui.SelectedPreset })
$btnOpenPreset.Add_Click({
    $file = Get-EasyPresetFile $script:Ui.SelectedPreset
    if (Test-Path -LiteralPath $file) { Start-Process -FilePath 'notepad.exe' -ArgumentList @('"' + $file + '"') }
})
$btnRunTest.Add_Click({ Start-UiPresetLiveTest -Which 'selected' })

function Update-UiBaseBox {
    $name = [string]$cmbBase.SelectedItem
    if ($name -eq '') { return }
    if (Test-Path -LiteralPath (Get-UiListPath $name)) { $baseBox.Text = Read-UiListText $name }
    else { $baseBox.Text = '(файл не найден)' }
    $baseBox.SelectionStart = 0
}
$cmbBase.Add_SelectedIndexChanged({ Update-UiBaseBox })
$btnBaseOpen.Add_Click({
    $path = Get-UiListPath ([string]$cmbBase.SelectedItem)
    if (Test-Path -LiteralPath $path) { Start-Process -FilePath 'notepad.exe' -ArgumentList @('"' + $path + '"') }
})
$btnBaseUpdate.Add_Click({
    if (-not (Confirm-Ui "Скачать свежий ipset-all.txt из интернета?`nТекущий файл будет заменён, рядом останется .backup.")) { return }
    Invoke-UiBusy {
        try { Invoke-EasyListUpdate -Yes }
        catch { Write-EasyLog ('Обновление не удалось: ' + $_.Exception.Message) 'ERR' }
    }
    $cmbBase.SelectedItem = 'ipset-all.txt'
    Update-UiBaseBox
})

$btnOpenFolder.Add_Click({ Start-Process -FilePath 'explorer.exe' -ArgumentList @((Get-EasyRoot)) })
$btnCheckRuntime.Add_Click({
    Invoke-UiBusy {
        $missing = @(Test-EasyRuntime)
        if ($missing.Count -eq 0) { Write-EasyLog 'Все файлы движка на месте.' 'OK' }
        else { Write-EasyLog ('Не хватает файлов: ' + ($missing -join ', ')) 'ERR' }
    }
})
$btnOpenServices.Add_Click({ Start-Process -FilePath 'services.msc' })
$btnOpenLogs.Add_Click({ Start-Process -FilePath 'explorer.exe' -ArgumentList @((Get-EasyLogDir)) })
$btnMakeReport.Add_Click({
    Invoke-UiBusy {
        try {
            $path = New-UiReport
            if (Confirm-Ui ('Отчёт сохранён:' + [Environment]::NewLine + $path + [Environment]::NewLine + [Environment]::NewLine + 'Открыть?')) {
                Start-Process -FilePath 'notepad.exe' -ArgumentList @('"' + $path + '"')
            }
        } catch { Show-UiError ('Не удалось собрать отчёт: ' + $_.Exception.Message) }
    }
})
$btnClearLogFile.Add_Click({
    if (-not (Confirm-Ui 'Очистить файл журнала logs\zapret-easy.log?')) { return }
    try {
        [IO.File]::WriteAllText((Join-Path (Get-EasyLogDir) 'zapret-easy.log'), '', (New-Object System.Text.UTF8Encoding($false)))
        Write-EasyLog 'Файл журнала очищен.' 'OK'
    } catch { Show-UiError ('Не удалось: ' + $_.Exception.Message) }
})

$btnDiagRun.Add_Click({
    Invoke-UiBusy {
        $collected = New-Object System.Collections.Generic.List[string]
        $script:SuppressDrain = $true
        $old = $script:EasyLogSink
        $script:EasyLogSink = {
            param($line, $level)
            $script:LogQueue.Enqueue([string]$line)
            $script:Ui.DiagLines.Add([string]$line)
        }
        $script:Ui.DiagLines = $collected
        try { Invoke-EasyDiagnostics -NoPrompt }
        catch { [void]$collected.Add('Ошибка диагностики: ' + $_.Exception.Message) }
        finally {
            $script:EasyLogSink = $old
            $script:SuppressDrain = $false
        }
        $script:Ui.DiagBox.Text = ($collected -join [Environment]::NewLine)
        $script:Ui.DiagBox.SelectionStart = 0
    }
})
$btnDiagOrphans.Add_Click({ Invoke-UiBusy { try { [void](Remove-EasyOrphanWinws2) } catch { Write-EasyLog ('Не удалось: ' + $_.Exception.Message) 'ERR' } }; Update-UiStatus })
$btnDiagReport.Add_Click({
    Invoke-UiBusy {
        try {
            $path = New-UiReport
            if (Confirm-Ui ('Отчёт сохранён:' + [Environment]::NewLine + $path + [Environment]::NewLine + [Environment]::NewLine + 'Открыть?')) {
                Start-Process -FilePath 'notepad.exe' -ArgumentList @('"' + $path + '"')
            }
        } catch { Show-UiError ('Не удалось собрать отчёт: ' + $_.Exception.Message) }
    }
})

$btnUpdateCheck.Add_Click({
    Invoke-UiBusy {
        try {
            $r = Test-EasyUpdate
            if (-not $r.Ok) {
                Write-EasyLog ('Не удалось проверить обновления: ' + $r.Error) 'WARN'
                Show-UiError ('Не удалось проверить обновления:' + [Environment]::NewLine + $r.Error + [Environment]::NewLine + [Environment]::NewLine + 'Страница релизов: ' + (Get-EasyReleasesPage))
                return
            }
            if ($r.HasUpdate) {
                $script:Ui.UpdatePill.Available = $true
                $script:Ui.UpdatePill.Text = 'Доступно обновление v' + $r.Latest
                $script:Ui.UpdatePill.Url = $r.Url
                $script:Header.Invalidate()
                Write-EasyLog ('Доступно обновление v' + $r.Latest + ': ' + $r.Url) 'OK'
                if (Confirm-Ui ('Доступна новая версия v' + $r.Latest + ' (у вас v' + $r.Current + ').' + [Environment]::NewLine + 'Открыть страницу загрузки?')) {
                    Start-Process ([string]$r.Url)
                }
            } else {
                Write-EasyLog ('У вас последняя версия: v' + $r.Current) 'OK'
                if (Confirm-Ui ('У вас последняя версия v' + $r.Current + '.' + [Environment]::NewLine + 'Открыть страницу всех релизов?')) {
                    Start-Process (Get-EasyReleasesPage)
                }
            }
        } catch { Write-EasyLog ('Проверка обновлений не удалась: ' + $_.Exception.Message) 'WARN' }
    }
})
$btnReinstallFiles.Add_Click({
    if (-not (Confirm-Ui 'Переустановить файлы программы?' + [Environment]::NewLine + [Environment]::NewLine + 'При следующем запуске EXE заново распакует движок, пресеты и скрипты. Ваши списки (*-user.txt) и настройки сохранятся.')) { return }
    Invoke-UiBusy {
        try {
            $root = Get-EasyRoot
            foreach ($marker in @('.version', '.stamp')) {
                $p2 = Join-Path $root $marker
                if (Test-Path -LiteralPath $p2) { Remove-Item -LiteralPath $p2 -Force }
            }
            Write-EasyLog 'Файлы будут переустановлены при следующем запуске Zapret2 Easy.' 'OK'
            [void][System.Windows.Forms.MessageBox]::Show('Готово. Закройте программу и запустите EXE снова — файлы восстановятся.', 'Zapret2 Easy', 'OK', 'Information')
        } catch { Show-UiError ('Не удалось: ' + $_.Exception.Message) }
    }
})

$btnUninstall.Add_Click({
    $msg = 'Удалить Zapret2 Easy полностью?' + [Environment]::NewLine + [Environment]::NewLine +
           'Будет удалено:' + [Environment]::NewLine +
           '  · служба и её автозапуск;' + [Environment]::NewLine +
           '  · папка программы со всеми файлами и логами;' + [Environment]::NewLine +
           '  · ваши списки и настройки в этой папке.' + [Environment]::NewLine + [Environment]::NewLine +
           'Драйвер WinDivert останется — он общий с другими программами.'
    if (-not (Confirm-Ui $msg)) { return }
    if (-not (Confirm-Ui 'Точно удалить? Отменить это будет нельзя.')) { return }

    $root = Get-EasyRoot
    $dataRoot = Split-Path -Parent $root
    Invoke-UiBusy {
        try {
            if ((Get-EasyServiceState) -ne 'NotInstalled') {
                try { [void](Remove-EasyService -WithDriver:$false) } catch { Write-EasyLog ('служба: ' + $_.Exception.Message) 'WARN' }
            }
            Write-EasyLog 'Служба удалена.' 'OK'
        } catch { }
    }
    # Удаляем всё, что можем, сразу: настройки, логи, списки, пресеты.
    Invoke-UiBusy {
        foreach ($junk in @('easy.settings.json', 'logs', 'lists', 'presets', 'lua', 'fake', 'core', 'bin', 'tools')) {
            $path = Join-Path $root $junk
            if (Test-Path -LiteralPath $path) {
                try { Remove-Item -LiteralPath $path -Recurse -Force -ErrorAction Stop }
                catch { Write-EasyLog ('не удалось удалить ' + $junk + ': ' + $_.Exception.Message) 'WARN' }
            }
        }
    }

    try { Start-Process -FilePath 'explorer.exe' -ArgumentList @($dataRoot) } catch { }

    [void][System.Windows.Forms.MessageBox]::Show(
        'Zapret2 Easy удалён: службы и автозапуска больше нет, файлы стёрты.' + [Environment]::NewLine + [Environment]::NewLine +
        'Осталась папка:' + [Environment]::NewLine + $dataRoot + [Environment]::NewLine + [Environment]::NewLine +
        'Она открыта в проводнике — удалите её вручную (Delete).' + [Environment]::NewLine +
        'Драйвер WinDivert в системе остаётся: он общий с другими программами.',
        'Zapret2 Easy', 'OK', 'Information')
    $script:Ui.Form.Close()
})
$btnLogClear.Add_Click({ Clear-UiLog })
$btnLogOpen.Add_Click({
    $path = Join-Path (Get-EasyLogDir) 'zapret-easy.log'
    if (Test-Path -LiteralPath $path) { Start-Process -FilePath 'notepad.exe' -ArgumentList @('"' + $path + '"') }
})
$btnLogCopy.Add_Click({ try { [System.Windows.Forms.Clipboard]::SetText($script:Ui.LogBox.Text) } catch { } })

# ===========================================================================
#  Таймеры
# ===========================================================================
$timerLog = New-Object System.Windows.Forms.Timer
$timerLog.Interval = 250
$timerLog.Add_Tick({ Receive-UiLog })
$timerLog.Start()

$timerStatus = New-Object System.Windows.Forms.Timer
$timerStatus.Interval = 5000
$timerStatus.Add_Tick({ Update-UiStatus })
$timerStatus.Start()

# ===========================================================================
#  Первичное заполнение
# ===========================================================================
$script:Ui.SelectedPreset = ''
$script:Ui.TestProcess = $null

try {
    Refresh-UiPresets

    $baseFiles = @(Get-ChildItem -LiteralPath (Join-Path (Get-EasyRoot) 'lists') -Filter '*.txt' -File -ErrorAction SilentlyContinue |
                   Where-Object { $_.Name -notlike '*-user*' } | Sort-Object Name | ForEach-Object { $_.Name })
    foreach ($f in $baseFiles) { [void]$cmbBase.Items.Add($f) }
    if ($cmbBase.Items.Count -gt 0) { $cmbBase.SelectedIndex = 0 }

    Select-UiListTab
    Update-UiSettings
    Update-UiStatus
    Show-UiPage 'home'

    Write-EasyLog ('Zapret2 Easy v' + $version['easy'] + ' (движок ' + $version['engine'] + '), папка: ' + (Get-EasyRoot)) 'INFO'
    if (-not $script:IsAdmin) { Write-EasyLog 'Нет прав администратора: установка и удаление службы недоступны.' 'WARN' }
} catch {
    Write-EasyLog ('Ошибка инициализации: ' + $_.Exception.Message) 'ERR'
}

# ===========================================================================
#  Запуск
# ===========================================================================
if ($SelfTestShot -ne '') {
    $map = @{ 0 = 'home'; 1 = 'presets'; 2 = 'lists'; 3 = 'settings'; 4 = 'diag'; 5 = 'about' }
    if ($map.ContainsKey($SelfTestTab)) { Show-UiPage $map[$SelfTestTab] }
    if ($SelfTestTab -eq 2 -and $innerLists -ne $null) { }
    $form.StartPosition = 'Manual'
    $form.Location = New-Object System.Drawing.Point(-32000, -32000)
    $form.ShowInTaskbar = $false
    [void]$form.Show()
    [System.Windows.Forms.Application]::DoEvents()
    Start-Sleep -Milliseconds 600
    [System.Windows.Forms.Application]::DoEvents()
    $bmp = New-Object System.Drawing.Bitmap($form.Width, $form.Height)
    $form.DrawToBitmap($bmp, (New-Object System.Drawing.Rectangle(0, 0, $form.Width, $form.Height)))
    $bmp.Save($SelfTestShot, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    $form.Close()
    Write-Host ('SHOT OK: ' + $SelfTestShot)
    exit 0
}

if ($SelfTest) {
    $form.Add_Shown({
        $script:SelfTimer = New-Object System.Windows.Forms.Timer
        $script:SelfTimer.Interval = 800
        $script:SelfTimer.Add_Tick({
            $script:SelfTimer.Stop()
            $script:Ui.SelfOk = $true
            $script:Ui.Form.Close()
        })
        $script:SelfTimer.Start()
    })
    [void]$form.ShowDialog()
    if ($script:Ui.SelfOk) { Write-Host 'SELFTEST OK'; exit 0 }
    Write-Host 'SELFTEST FAIL'; exit 1
}

# при показе окна: тёмная шапка, прокрутка к выбранному пресету, проверка обновлений
$form.Add_Shown({
    try { [DarkTitle]::Apply($form.Handle) } catch { }
    Select-UiPreset -Name $script:Ui.SelectedPreset -Silent

    # Проверка обновлений — в отдельном runspace: окно не ждёт сеть ни мгновения.
    try {
        $script:UpdateShell = [PowerShell]::Create()
        [void]$script:UpdateShell.AddScript({
            param($url)
            try {
                [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
                $r = Invoke-WebRequest -Uri $url -UseBasicParsing -TimeoutSec 10 -Headers @{ 'User-Agent' = 'Zapret2-Easy' } -ErrorAction Stop
                return $r.Content
            } catch {
                return ('ERR|' + $_.Exception.Message)
            }
        }).AddArgument((Get-EasyReleasesApi))
        $script:UpdateHandle = $script:UpdateShell.BeginInvoke()
        $script:UpdateTicks = 0
    } catch {
        $script:UpdateHandle = $null
    }

    if ($script:UpdateHandle) {
        $script:UpdateTimer = New-Object System.Windows.Forms.Timer
        $script:UpdateTimer.Interval = 400
        $script:UpdateTimer.Add_Tick({
            $script:UpdateTicks++
            if ($script:UpdateTicks -gt 40) {
                $script:UpdateTimer.Stop()
                Write-EasyLog 'Проверка обновлений: нет ответа от GitHub.' 'DBG'
                try { $script:UpdateShell.Stop() } catch { }
                try { $script:UpdateShell.Dispose() } catch { }
                $script:UpdateHandle = $null
                return
            }
            if (-not $script:UpdateHandle.IsCompleted) { return }

            $script:UpdateTimer.Stop()
            try {
                $content = [string]($script:UpdateShell.EndInvoke($script:UpdateHandle))
                if ($content.StartsWith('ERR|')) {
                    Write-EasyLog ('Проверка обновлений: ' + $content.Substring(4)) 'DBG'
                } else {
                    $json = $content | ConvertFrom-Json
                    $tag = [string]$json.tag_name
                    if (-not [string]::IsNullOrWhiteSpace($tag)) {
                        $latest = $tag.TrimStart('v', 'V')
                        $current = (Get-EasyVersionInfo)['easy']
                        $url = (Get-EasyReleasesPage)
                        if (-not [string]::IsNullOrWhiteSpace([string]$json.html_url)) { $url = [string]$json.html_url }
                        if ((Compare-EasyVersion $latest $current) -gt 0) {
                            $script:Ui.UpdatePill.Available = $true
                            $script:Ui.UpdatePill.Text = 'Доступно обновление v' + $latest
                            $script:Ui.UpdatePill.Url = $url
                            $script:Header.Invalidate()
                            Write-EasyLog ('Доступно обновление: v' + $latest + ' — ' + $url) 'OK'
                        } else {
                            Write-EasyLog ('У вас последняя версия: v' + $current) 'INFO'
                        }
                    }
                }
            } catch {
                Write-EasyLog ('Проверка обновлений: ' + $_.Exception.Message) 'DBG'
            } finally {
                try { $script:UpdateShell.Dispose() } catch { }
                $script:UpdateHandle = $null
            }
        })
        $script:UpdateTimer.Start()
    }
})

[void]$form.ShowDialog()
exit 0