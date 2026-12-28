param(
  [string]$ProjectRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path,
  [string]$LogoPath = ""
)

# Fylura 安装器 / 卸载器品牌图
# 视觉与产品界面一致：浅色、安静、只有少量主色（#1071DC）作强调。
#   installerSidebar.bmp  164x314  欢迎页 / 完成页左侧
#   installerHeader.bmp   150x57   所有向导页顶部（卸载器复用同一张）

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

$buildDir = Join-Path $ProjectRoot "build"
if (-not $LogoPath) { $LogoPath = Join-Path $buildDir "icon.png" }
if (!(Test-Path -LiteralPath $LogoPath)) { throw "Logo not found: $LogoPath" }

$script:FontCjk = "Microsoft YaHei UI"
$script:FontUi = "Segoe UI"

function New-BrandColor([int]$r, [int]$g, [int]$b) {
  return [System.Drawing.Color]::FromArgb(255, $r, $g, $b)
}
function New-BrandAlphaColor([int]$a, [int]$r, [int]$g, [int]$b) {
  return [System.Drawing.Color]::FromArgb($a, $r, $g, $b)
}

function New-RoundedPath {
  param([float]$X, [float]$Y, [float]$Width, [float]$Height, [float]$Radius)
  $path = New-Object System.Drawing.Drawing2D.GraphicsPath
  $d = $Radius * 2
  $path.AddArc($X, $Y, $d, $d, 180, 90)
  $path.AddArc(($X + $Width - $d), $Y, $d, $d, 270, 90)
  $path.AddArc(($X + $Width - $d), ($Y + $Height - $d), $d, $d, 0, 90)
  $path.AddArc($X, ($Y + $Height - $d), $d, $d, 90, 90)
  $path.CloseFigure()
  return $path
}

function New-Canvas {
  param([int]$Width, [int]$Height)
  $bitmap = New-Object System.Drawing.Bitmap $Width, $Height, ([System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
  $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
  $graphics.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
  $graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
  $graphics.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
  $graphics.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit
  return @{ Bitmap = $bitmap; Graphics = $graphics }
}

function Draw-Logo {
  param(
    [System.Drawing.Graphics]$Graphics,
    [System.Drawing.Bitmap]$Logo,
    [float]$X, [float]$Y, [float]$Size
  )

  # 浅色图标使用柔和阴影，以便和白色背景区分。
  $shadow = New-RoundedPath ($X + 1) ($Y + 2) $Size $Size ($Size * 0.24)
  $shadowBrush = New-Object System.Drawing.SolidBrush (New-BrandAlphaColor 16 20 40 70)
  $Graphics.FillPath($shadowBrush, $shadow)
  $shadowBrush.Dispose(); $shadow.Dispose()

  $Graphics.DrawImage($Logo, $X, $Y, $Size, $Size)

  $edge = New-RoundedPath $X $Y $Size $Size ($Size * 0.24)
  $edgePen = New-Object System.Drawing.Pen (New-BrandAlphaColor 38 60 82 110), 1
  $Graphics.DrawPath($edgePen, $edge)
  $edgePen.Dispose(); $edge.Dispose()
}

function Draw-BrandSidebar {
  param([System.Drawing.Bitmap]$Logo, [string]$Path)

  $canvas = New-Canvas 164 314
  $g = $canvas.Graphics
  $bmp = $canvas.Bitmap

  # 底色：极淡的蓝白渐变，与主界面的 canvas 同族
  $bg = New-Object System.Drawing.Drawing2D.LinearGradientBrush `
    ([System.Drawing.Rectangle]::new(0, 0, 164, 314)), (New-BrandColor 253 254 255), (New-BrandColor 236 243 251), `
    ([System.Drawing.Drawing2D.LinearGradientMode]::Vertical)
  $g.FillRectangle($bg, 0, 0, 164, 314)
  $bg.Dispose()

  $center = New-Object System.Drawing.StringFormat
  $center.Alignment = [System.Drawing.StringAlignment]::Center
  $center.LineAlignment = [System.Drawing.StringAlignment]::Center

  Draw-Logo -Graphics $g -Logo $Logo -X 59 -Y 46 -Size 46

  $titleFont = New-Object System.Drawing.Font $script:FontUi, 13, ([System.Drawing.FontStyle]::Bold), ([System.Drawing.GraphicsUnit]::Point)
  $subFont = New-Object System.Drawing.Font $script:FontCjk, 7, ([System.Drawing.FontStyle]::Regular), ([System.Drawing.GraphicsUnit]::Point)
  $featureFont = New-Object System.Drawing.Font $script:FontCjk, 7.5, ([System.Drawing.FontStyle]::Regular), ([System.Drawing.GraphicsUnit]::Point)
  $titleBrush = New-Object System.Drawing.SolidBrush (New-BrandColor 22 32 44)
  $subBrush = New-Object System.Drawing.SolidBrush (New-BrandColor 100 117 138)
  $featureBrush = New-Object System.Drawing.SolidBrush (New-BrandColor 76 93 112)

  $g.DrawString("Fylura", $titleFont, $titleBrush, ([System.Drawing.RectangleF]::new(0, 104, 164, 24)), $center)
  $g.DrawString("本地优先的文件管理", $subFont, $subBrush, ([System.Drawing.RectangleF]::new(0, 128, 164, 16)), $center)

  $linePen = New-Object System.Drawing.Pen (New-BrandColor 221 230 241), 1
  $g.DrawLine($linePen, 48, 158, 116, 158)
  $linePen.Dispose()

  $features = @("快速搜索", "整理文件", "安全回收站")
  $y = 176
  foreach ($feature in $features) {
    $dot = New-Object System.Drawing.SolidBrush (New-BrandColor 16 113 220)
    $g.FillEllipse($dot, 26, ($y + 5), 3, 3)
    $dot.Dispose()
    $g.DrawString($feature, $featureFont, $featureBrush, ([System.Drawing.RectangleF]::new(34, $y, 110, 16)))
    $y += 20
  }

  $titleBrush.Dispose(); $subBrush.Dispose(); $featureBrush.Dispose()
  $titleFont.Dispose(); $subFont.Dispose(); $featureFont.Dispose(); $center.Dispose()

  $g.Dispose()
  $bmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Bmp)
  $bmp.Dispose()
}

function Draw-BrandHeader {
  param([System.Drawing.Bitmap]$Logo, [string]$Path)

  $canvas = New-Canvas 150 57
  $g = $canvas.Graphics
  $bmp = $canvas.Bitmap

  # 向导页头部本身是白底，这里保持纯白，避免出现色块边界
  $bg = New-Object System.Drawing.SolidBrush (New-BrandColor 255 255 255)
  $g.FillRectangle($bg, 0, 0, 150, 57)
  $bg.Dispose()

  Draw-Logo -Graphics $g -Logo $Logo -X 13 -Y 15 -Size 26

  $titleFont = New-Object System.Drawing.Font $script:FontUi, 10, ([System.Drawing.FontStyle]::Bold), ([System.Drawing.GraphicsUnit]::Point)
  $titleBrush = New-Object System.Drawing.SolidBrush (New-BrandColor 22 32 44)
  $g.DrawString("Fylura", $titleFont, $titleBrush, 47, 17)
  $titleBrush.Dispose(); $titleFont.Dispose()

  $g.Dispose()
  $bmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Bmp)
  $bmp.Dispose()
}

$logo = [System.Drawing.Bitmap]::FromFile((Resolve-Path -LiteralPath $LogoPath).Path)
try {
  Draw-BrandSidebar -Logo $logo -Path (Join-Path $buildDir "installerSidebar.bmp")
  Draw-BrandHeader -Logo $logo -Path (Join-Path $buildDir "installerHeader.bmp")
} finally {
  $logo.Dispose()
}

Get-ChildItem -LiteralPath $buildDir -Filter "installer*.bmp" | Select-Object Name, Length
