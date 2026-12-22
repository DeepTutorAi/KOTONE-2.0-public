# Build-time NSIS asset preparation
# Converts Kotone artwork to NSIS-compatible formats without modifying originals.
# Run from: src-tauri/
# Usage: powershell -ExecutionPolicy Bypass -File nsis/prepare_assets.ps1

param(
    [string]$WorkspaceRoot = (Resolve-Path "$PSScriptRoot\..\..")
)

$ErrorActionPreference = "Stop"

$assetsDir = Join-Path $WorkspaceRoot "assets"
$nsisOutDir = Join-Path $WorkspaceRoot "src-tauri\nsis\generated"
$sourcePng = Join-Path $assetsDir "kotone_setup_welcome_1920x1080.png"
$sidebarBmp = Join-Path $nsisOutDir "kotone_sidebar.bmp"

Write-Host "=== Kotone NSIS asset preparation ==="

if (-not (Test-Path $nsisOutDir)) {
    New-Item -ItemType Directory -Force -Path $nsisOutDir | Out-Null
}

Write-Host "Preparing installer artwork..."

if (Test-Path $sourcePng) {
    Add-Type -AssemblyName System.Drawing

    $img = [System.Drawing.Image]::FromFile($sourcePng)

    # NSIS sidebar is a narrow portrait bitmap (164x314). The welcome artwork is
    # a wide 16:9 scene with Kotone intentionally placed on the left, so center
    # cropping cuts away the character and leaves only a hand. Crop the left
    # character safe area instead, preserving the final NSIS aspect ratio.
    $targetRatio = 164.0 / 314.0
    $cropHeight = [int]($img.Height * 0.94)
    $cropWidth = [int]($cropHeight * $targetRatio)
    $offsetX = [int]($img.Width * 0.035)
    $offsetY = [int]($img.Height * 0.015)

    if (($offsetX + $cropWidth) -gt $img.Width) {
        $offsetX = [Math]::Max(0, $img.Width - $cropWidth)
    }
    if (($offsetY + $cropHeight) -gt $img.Height) {
        $offsetY = [Math]::Max(0, $img.Height - $cropHeight)
    }

    $cropRect = [System.Drawing.Rectangle]::new($offsetX, $offsetY, $cropWidth, $cropHeight)

    $cropped = $img.Clone($cropRect, $img.PixelFormat)
    $resized = [System.Drawing.Bitmap]::new(164, 314)
    $g = [System.Drawing.Graphics]::FromImage($resized)
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.DrawImage($cropped, 0, 0, 164, 314)
    $g.Dispose()
    $cropped.Dispose()
    $img.Dispose()

    $resized.Save($sidebarBmp, [System.Drawing.Imaging.ImageFormat]::Bmp)
    $resized.Dispose()

    Write-Host "  OK: Created installer sidebar image from Kotone safe-area crop"
} else {
    Write-Host "  WARNING: Welcome image not found, skipping sidebar"
}

Write-Host "=== Done ==="
