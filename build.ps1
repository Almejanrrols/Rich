[CmdletBinding()]
param(
    [switch]$SkipTests
)

# Compila Rich en release y copia el ejecutable a dist\Rich.exe.
#
# No necesita Visual Studio Build Tools ni el Windows SDK: si la toolchain GNU
# de Rust esta disponible usa x86_64-pc-windows-gnu con el enlazador rust-lld
# que ya viene con Rust. Si solo hay toolchain MSVC, compila con la toolchain
# activa (en ese caso si se necesita el enlazador de MSVC).

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$manifest = Join-Path $root 'Cargo.toml'

function Find-Tool {
    param([string]$Name)
    $command = Get-Command $Name -ErrorAction SilentlyContinue
    if ($command) { return $command.Source }
    $fallback = Join-Path $env:USERPROFILE ".cargo\bin\$Name.exe"
    if (Test-Path $fallback) { return $fallback }
    return $null
}

$cargo = Find-Tool 'cargo'
if (-not $cargo) { throw 'No se encontró cargo. Instala Rust o añade cargo al PATH.' }

$rustc = Find-Tool 'rustc'
$rustup = Find-Tool 'rustup'

$rustHost = ''
if ($rustc) {
    $hostLine = (& $rustc -vV | Select-String -Pattern '^host:').Line
    if ($hostLine) { $rustHost = $hostLine.Substring(5).Trim() }
}

$installedTargets = @()
if ($rustup) {
    $installedTargets = @(& $rustup target list --installed 2>$null)
}

$target = $null
$gnuTarget = 'x86_64-pc-windows-gnu'
if ($rustHost -like '*windows-gnu*') {
    # La toolchain activa ya es GNU: rust-lld evita depender de binutils/ld.
    $env:RUSTFLAGS = '-C linker=rust-lld'
} elseif ($installedTargets -contains $gnuTarget) {
    $target = $gnuTarget
    $env:RUSTFLAGS = '-C linker=rust-lld'
} else {
    Write-Warning 'No se encontró la toolchain GNU de Rust; se compilará con la toolchain activa (puede requerir Visual Studio Build Tools).'
}

$common = @('--locked', '--manifest-path', $manifest)
if ($target) { $common += @('--target', $target) }

if (-not $SkipTests) {
    & $cargo test @common
    if ($LASTEXITCODE -ne 0) { throw "cargo test terminó con código $LASTEXITCODE" }
}

& $cargo build --release @common
if ($LASTEXITCODE -ne 0) { throw "cargo build terminó con código $LASTEXITCODE" }

$targetDir = if ($target) { Join-Path $root "target\$target\release" } else { Join-Path $root 'target\release' }
$exe = Join-Path $targetDir 'rich.exe'
if (-not (Test-Path $exe)) { throw "No se encontró el ejecutable compilado: $exe" }

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Path $dist -Force | Out-Null
$destination = Join-Path $dist 'Rich.exe'
Copy-Item -LiteralPath $exe -Destination $destination -Force

Write-Host "Rich compilado: $destination"
