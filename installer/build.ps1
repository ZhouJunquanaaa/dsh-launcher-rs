<#
.SYNOPSIS
    构建 dsh-launcher-rs Release 二进制、Inno Setup 安装包（支持自选目录）以及热更新/便携包。

.EXAMPLE
    .\installer\build.ps1
    .\installer\build.ps1 -SkipCargo
    .\installer\build.ps1 -Portable
#>
[CmdletBinding()]
param(
    [switch]$SkipCargo,
    [switch]$Portable
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent

# 读取 Cargo.toml 版本号并同步到 .iss
$cargoToml = Get-Content (Join-Path $root 'src-tauri\Cargo.toml') -Raw
$verMatch = [regex]::Match($cargoToml, '(?m)^version\s*=\s*"([^"]+)"')
if (-not $verMatch.Success) { throw '无法从 src-tauri\Cargo.toml 读取 version' }
$appVersion = $verMatch.Groups[1].Value
Write-Host "版本号：$appVersion" -ForegroundColor Cyan

# 1. 编译 Release 二进制
if (-not $SkipCargo) {
    if (Test-Path 'C:\msys64\ucrt64\bin') {
        $env:PATH = "C:\msys64\ucrt64\bin;$env:PATH"
    }
    Push-Location $root
    try {
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release 失败：$LASTEXITCODE" }
    } finally {
        Pop-Location
    }
}

$exe = Join-Path $root 'target\release\dsh-launcher-rs.exe'
$loader = Join-Path $root 'target\release\WebView2Loader.dll'
if (-not (Test-Path $exe)) { throw "找不到编译产物：$exe" }
if (-not (Test-Path $loader)) { throw "找不到 WebView2Loader.dll：$loader" }

Write-Host ("主程序：{0} ({1:N2} MB)" -f $exe, ((Get-Item $exe).Length / 1MB)) -ForegroundColor Green

# 2. 编译 Inno Setup 安装包
$iscc = @(
    (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'),
    'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
    'C:\Program Files\Inno Setup 6\ISCC.exe'
) | Where-Object { Test-Path $_ } | Select-Object -First 1

if (-not $iscc) {
    throw '找不到 ISCC.exe。请先安装 Inno Setup 6：winget install JRSoftware.InnoSetup'
}

Write-Host "使用 Inno Setup：$iscc" -ForegroundColor Cyan
& $iscc "/DAppVersion=$appVersion" (Join-Path $PSScriptRoot 'dsh-launcher-rs.iss')
if ($LASTEXITCODE -ne 0) { throw "ISCC 编译失败：$LASTEXITCODE" }

$outDir = Join-Path $PSScriptRoot 'Output'
$setup = Join-Path $outDir ("dsh-launcher-rs-setup-$appVersion.exe")
Write-Host ("安装包：{0} ({1:N2} MB)" -f $setup, ((Get-Item $setup).Length / 1MB)) -ForegroundColor Green

# 3. 生成热更新包（zip）
$hotStage = Join-Path $env:TEMP ('dsh-launcher-rs-update-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $hotStage -Force | Out-Null
try {
    Copy-Item $exe $hotStage
    Copy-Item $loader $hotStage
    Copy-Item (Join-Path $root 'src-tauri\icons\icon.ico') $hotStage
    Copy-Item (Join-Path $root 'README.md') $hotStage

    $hotZip = Join-Path $outDir ("dsh-launcher-rs-update-$appVersion.zip")
    Remove-Item $hotZip -Force -ErrorAction SilentlyContinue
    Compress-Archive -Path (Join-Path $hotStage '*') -DestinationPath $hotZip
    Write-Host ("热更新包：{0} ({1:N2} MB)" -f $hotZip, ((Get-Item $hotZip).Length / 1MB)) -ForegroundColor Green
} finally {
    Remove-Item $hotStage -Recurse -Force -ErrorAction SilentlyContinue
}

if ($Portable) {
    $portZip = Join-Path $outDir ("dsh-launcher-rs-portable-$appVersion.zip")
    Copy-Item $hotZip $portZip -Force
    Write-Host ("绿色便携包：{0} ({1:N2} MB)" -f $portZip, ((Get-Item $portZip).Length / 1MB)) -ForegroundColor Green
}
