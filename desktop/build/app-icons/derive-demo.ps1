# Draws the demo icon from the app icon: the same mark, drained of colour, so a
# demo window is told apart from the installed one at a glance in the taskbar
# and Alt+Tab. Run it after the master icon changes; the output is committed,
# like the rest of build/app-icons, because the Manager loads it at runtime and
# a build never regenerates it.
#
#   pwsh -NoProfile -File desktop/build/app-icons/derive-demo.ps1
param(
    [string]$Source = (Join-Path $PSScriptRoot 'mundus.png'),
    [string]$Png = (Join-Path $PSScriptRoot 'mundus-demo.png'),
    [string]$Ico = (Join-Path $PSScriptRoot 'mundus-demo.ico'),
    # The master's mark is a saturated red; its luma alone lands near the tile's
    # own grey and the icon reads as a smudge at 16pt. The gain lifts the mark
    # without touching the tile, whose channels are already dark.
    [double]$Gain = 1.45
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

# Rec. 601 luma in each output channel: the colour is gone, the shape and the
# alpha edge stay exactly where the master put them.
$matrix = New-Object System.Drawing.Imaging.ColorMatrix
$matrix.Matrix00 = 0.299 * $Gain
$matrix.Matrix01 = 0.299 * $Gain
$matrix.Matrix02 = 0.299 * $Gain
$matrix.Matrix10 = 0.587 * $Gain
$matrix.Matrix11 = 0.587 * $Gain
$matrix.Matrix12 = 0.587 * $Gain
$matrix.Matrix20 = 0.114 * $Gain
$matrix.Matrix21 = 0.114 * $Gain
$matrix.Matrix22 = 0.114 * $Gain
$matrix.Matrix33 = 1.0
$matrix.Matrix44 = 1.0

function Convert-Grey([System.Drawing.Bitmap]$bitmap) {
    $grey = New-Object System.Drawing.Bitmap $bitmap.Width, $bitmap.Height, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $graphics = [System.Drawing.Graphics]::FromImage($grey)
    $graphics.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceCopy
    $graphics.Clear([System.Drawing.Color]::Transparent)
    $attributes = New-Object System.Drawing.Imaging.ImageAttributes
    $attributes.SetColorMatrix($matrix)
    $rect = New-Object System.Drawing.Rectangle 0, 0, $bitmap.Width, $bitmap.Height
    $graphics.DrawImage($bitmap, $rect, 0, 0, $bitmap.Width, $bitmap.Height, [System.Drawing.GraphicsUnit]::Pixel, $attributes)
    $graphics.Dispose()
    return $grey
}

function Resize([System.Drawing.Bitmap]$bitmap, [int]$size) {
    $scaled = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $graphics = [System.Drawing.Graphics]::FromImage($scaled)
    $graphics.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceCopy
    $graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $graphics.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $graphics.Clear([System.Drawing.Color]::Transparent)
    $graphics.DrawImage($bitmap, (New-Object System.Drawing.Rectangle 0, 0, $size, $size))
    $graphics.Dispose()
    return $scaled
}

function Png-Bytes([System.Drawing.Bitmap]$bitmap) {
    $stream = New-Object System.IO.MemoryStream
    $bitmap.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
    $bytes = $stream.ToArray()
    $stream.Dispose()
    return , $bytes
}

$master = [System.Drawing.Bitmap]::FromFile($Source)
$grey = Convert-Grey $master
$grey.Save($Png, [System.Drawing.Imaging.ImageFormat]::Png)
$master.Dispose()

# Windows takes the size it needs from the frames in the file, so carry every
# size the shell asks for: the titlebar at 100% to 300% and the task switcher.
$sizes = 16, 24, 32, 48, 64, 128, 256
$frames = @()
foreach ($size in $sizes) {
    $scaled = Resize $grey $size
    $frames += , (Png-Bytes $scaled)
    $scaled.Dispose()
}
$grey.Dispose()

$header = New-Object System.IO.MemoryStream
$writer = New-Object System.IO.BinaryWriter $header
$writer.Write([UInt16]0)             # reserved
$writer.Write([UInt16]1)             # 1 = icon
$writer.Write([UInt16]$frames.Count)
$offset = 6 + 16 * $frames.Count
for ($index = 0; $index -lt $frames.Count; $index++) {
    $size = $sizes[$index]
    # 256 is written as 0: the directory keeps the side in one byte.
    $writer.Write([Byte]$(if ($size -ge 256) { 0 } else { $size }))
    $writer.Write([Byte]$(if ($size -ge 256) { 0 } else { $size }))
    $writer.Write([Byte]0)           # palette entries
    $writer.Write([Byte]0)           # reserved
    $writer.Write([UInt16]1)         # colour planes
    $writer.Write([UInt16]32)        # bits per pixel
    $writer.Write([UInt32]$frames[$index].Length)
    $writer.Write([UInt32]$offset)
    $offset += $frames[$index].Length
}
foreach ($frame in $frames) { $writer.Write([byte[]]$frame) }
$writer.Flush()
[System.IO.File]::WriteAllBytes($Ico, $header.ToArray())
$writer.Dispose()

"$Png, $Ico ($($frames.Count) frames: $($sizes -join ', '))"
