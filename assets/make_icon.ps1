# Photo Sync 앱 아이콘(.ico) 생성 스크립트
# 파란색 그라데이션 둥근 사각형 + 흰색 "A" 글자 + 좌하단 각도기 삼각형 강조
# 다중 크기(16~256) PNG 항목 ICO로 저장 → assets/app_icon.ico
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

$dir = Split-Path -Parent $MyInvocation.MyCommand.Path
$outIco = Join-Path $dir "app_icon.ico"

function New-IconBitmap([int]$size) {
    $bmp = New-Object System.Drawing.Bitmap($size, $size)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.Clear([System.Drawing.Color]::Transparent)

    # 기준(256) 좌표를 size로 스케일
    $s = $size / 256.0
    $sc = { param($v) [int][math]::Round($v * $s) }

    # 둥근 사각형 배경 (파란색 세로 그라데이션: 밝은 남색 → 짙은 남색)
    $bgTop = [System.Drawing.Color]::FromArgb(255, 61, 127, 232)
    $bgBot = [System.Drawing.Color]::FromArgb(255, 24, 82, 178)
    $x = & $sc 8; $y = & $sc 8
    $w = & $sc 240; $h = & $sc 240
    $r = & $sc 52
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $path.AddArc($x, $y, $r, $r, 180, 90)
    $path.AddArc($x + $w - $r, $y, $r, $r, 270, 90)
    $path.AddArc($x + $w - $r, $y + $h - $r, $r, $r, 0, 90)
    $path.AddArc($x, $y + $h - $r, $r, $r, 90, 90)
    $path.CloseFigure()
    $bgBrush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        (New-Object System.Drawing.Rectangle($x, $y, $w, $h)), $bgTop, $bgBot,
        [System.Drawing.Drawing2D.LinearGradientMode]::Vertical)
    $g.FillPath($bgBrush, $path)
    # 배경 클리핑: 이후 그림이 둥근 사각형 밖으로 나가지 않음
    $g.SetClip($path)

    $white = [System.Drawing.Color]::White

    # 좌하단 각도기 삼각형 강조 (반투명 흰색)
    $tri = New-Object System.Drawing.Drawing2D.GraphicsPath
    $t1x = & $sc 8;  $t1y = & $sc 248
    $t2x = & $sc 8;  $t2y = & $sc 128
    $t3x = & $sc 128; $t3y = & $sc 248
    $tri.AddPolygon([System.Drawing.Point[]]@(
        (New-Object System.Drawing.Point($t1x, $t1y)),
        (New-Object System.Drawing.Point($t2x, $t2y)),
        (New-Object System.Drawing.Point($t3x, $t3y))))
    $triBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(56, 255, 255, 255))
    $g.FillPath($triBrush, $tri)

    # 흰색 "A" 글자 (Arial Bold, 중앙 정렬)
    $fontSize = [float][math]::Max(9, 168 * $s)
    $font = New-Object System.Drawing.Font("Arial", $fontSize,
        [System.Drawing.FontStyle]::Bold, [System.Drawing.GraphicsUnit]::Pixel)
    $sf = New-Object System.Drawing.StringFormat
    $sf.Alignment = [System.Drawing.StringAlignment]::Center
    $sf.LineAlignment = [System.Drawing.StringAlignment]::Center
    $wBrush = New-Object System.Drawing.SolidBrush($white)
    # 글리프 중심 보정: A 기준 약간 아래로
    $rect = New-Object System.Drawing.RectangleF(([float](& $sc 8)), ([float](& $sc 20)), ([float]$w), ([float]$h))
    $g.DrawString("A", $font, $wBrush, $rect, $sf)

    $g.Dispose()
    return $bmp
}

# 각 크기별 PNG 인코딩
$sizes = @(16, 24, 32, 48, 64, 128, 256)
$pngs = @()
foreach ($sz in $sizes) {
    $bmp = New-IconBitmap $sz
    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $pngs += ,@($sz, $ms.ToArray())
    $bmp.Dispose(); $ms.Dispose()
}

# ICO 파일 기록 (ICONDIR + ICONDIRENTRY[] + PNG 데이터)
$fs = [System.IO.File]::Create($outIco)
$bw = New-Object System.IO.BinaryWriter($fs)
$bw.Write([UInt16]0)                      # reserved
$bw.Write([UInt16]1)                      # type: icon
$bw.Write([UInt16]$pngs.Count)            # count
$offset = 6 + 16 * $pngs.Count
foreach ($p in $pngs) {
    $sz = $p[0]; $data = $p[1]
    $bw.Write([Byte]($(if ($sz -ge 256) { 0 } else { $sz })))  # width (0=256)
    $bw.Write([Byte]($(if ($sz -ge 256) { 0 } else { $sz })))  # height
    $bw.Write([Byte]0)                    # palette
    $bw.Write([Byte]0)                    # reserved
    $bw.Write([UInt16]1)                  # planes
    $bw.Write([UInt16]32)                 # bit count
    $bw.Write([UInt32]$data.Length)       # size
    $bw.Write([UInt32]$offset)            # offset
    $offset += $data.Length
}
foreach ($p in $pngs) { $bw.Write($p[1]) }
$bw.Close(); $fs.Close()
Write-Output "ico saved: $outIco ($((Get-Item $outIco).Length) bytes)"