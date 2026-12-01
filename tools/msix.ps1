# Empaqueta Sombra como MSIX para la Microsoft Store (la Store lo firma al publicarlo).
#
#   tools/msix.ps1 [-Exe src-tauri/target/release/sombra.exe] [-Out dist] [-Register]
#
# Identidad del paquete (Partner Center → Identidad del producto). Sin ellas se usa una
# identidad de prueba, válida para comprobar el paquete pero no para subirlo a la Store:
#   MSIX_NAME            Package/Identity/Name
#   MSIX_PUBLISHER       Package/Identity/Publisher (CN=...)
#   MSIX_PUBLISHER_NAME  Package/Properties/PublisherDisplayName
#   MSIX_VERSION         opcional; por defecto la de tauri.conf.json + ".0"
# -Register instala la carpeta del paquete sin firmar (modo desarrollador), para probarlo.
param(
    [string]$Exe = "src-tauri/target/release/sombra.exe",
    [string]$Out = "dist",
    [switch]$Register
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

function Get-Value($name, $default) {
    $v = [Environment]::GetEnvironmentVariable($name)
    if ([string]::IsNullOrWhiteSpace($v)) { return $default }
    return $v.Trim()
}

$conf = Get-Content (Join-Path $root "src-tauri/tauri.conf.json") -Raw | ConvertFrom-Json
$name = Get-Value "MSIX_NAME" "Sombra.Prueba"
$publisher = Get-Value "MSIX_PUBLISHER" "CN=Sombra Prueba"
$publisherName = Get-Value "MSIX_PUBLISHER_NAME" "Sombra"
$version = Get-Value "MSIX_VERSION" ($conf.version + ".0")
if ($version -notmatch '^\d+\.\d+\.\d+\.0$') { throw "Versión MSIX no válida: $version (la Store exige x.y.z.0)" }

# Herramientas del SDK de Windows (las trae el runner de GitHub y Visual Studio).
$bin = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" -ErrorAction SilentlyContinue |
    Sort-Object FullName | Select-Object -Last 1
if (-not $bin) { throw "No se encuentra makeappx.exe (Windows SDK)" }
$makeappx = $bin.FullName
$makepri = Join-Path $bin.DirectoryName "makepri.exe"

$exePath = if ([IO.Path]::IsPathRooted($Exe)) { $Exe } else { Join-Path $root $Exe }
if (-not (Test-Path $exePath)) { throw "No existe $exePath (compila antes)" }
$outDir = if ([IO.Path]::IsPathRooted($Out)) { $Out } else { Join-Path $root $Out }
$layout = Join-Path $outDir "msix-layout"
if (Test-Path $layout) { Remove-Item -Recurse -Force $layout }
New-Item -ItemType Directory -Force $layout | Out-Null

Copy-Item $exePath (Join-Path $layout "sombra.exe")
Copy-Item -Recurse (Join-Path $root "src-tauri/msix/Assets") (Join-Path $layout "Assets")
Copy-Item (Join-Path $root "LICENSE") (Join-Path $layout "LICENSE.txt")

# Los valores van dentro de atributos XML: se escapan.
$esc = { param($s) [Security.SecurityElement]::Escape($s) }
$manifest = (Get-Content (Join-Path $root "src-tauri/msix/AppxManifest.xml") -Raw -Encoding UTF8).
    Replace("@NAME@", (& $esc $name)).
    Replace("@PUBLISHER@", (& $esc $publisher)).
    Replace("@PUBLISHER_NAME@", (& $esc $publisherName)).
    Replace("@VERSION@", $version)
[IO.File]::WriteAllText((Join-Path $layout "AppxManifest.xml"), $manifest, (New-Object Text.UTF8Encoding $false))

# resources.pri: índice de los iconos (y de los idiomas declarados).
$priConf = Join-Path $outDir "priconfig.xml"
& $makepri createconfig /cf $priConf /dq "es-ES_en-US" /pv 10.0.0 /o | Out-Null
if ($LASTEXITCODE) { throw "makepri createconfig falló" }
& $makepri new /pr $layout /cf $priConf /mn (Join-Path $layout "AppxManifest.xml") /of (Join-Path $layout "resources.pri") /o | Out-Null
if ($LASTEXITCODE) { throw "makepri new falló" }

$msix = Join-Path $outDir "Sombra_${version}_x64.msix"
& $makeappx pack /d $layout /p $msix /o
if ($LASTEXITCODE) { throw "makeappx pack falló" }
Write-Host "Paquete: $msix ($name, $publisher, $version)"

if ($Register) {
    Add-AppxPackage -Register (Join-Path $layout "AppxManifest.xml") -ForceApplicationShutdown
    $pkg = Get-AppxPackage -Name $name
    Write-Host "Instalado: $($pkg.PackageFamilyName)"
}
