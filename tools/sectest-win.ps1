# Pruebas automáticas (SOMBRA_SECTEST) en Windows, con la versión de pruebas compilada en este PC.
# Usa su propia carpeta de datos: no toca la Sombra instalada, ni sus datos, ni la tuya abierta.
#
#   tools/sectest-win.ps1 -Modo errores [-Segundos 300] [-Exe D:\sombra-target-win\debug\sombra.exe]
#   tools/sectest-win.ps1 -Modo sesion -Fase 1   (y luego -Fase 2, con la misma carpeta de datos)
#
# Solo cierra la copia que abre (por su número de proceso), nunca otra Sombra.
# Sale con error si la prueba no llega al final o Sombra se rompe (para GitHub Actions).
param(
    [Parameter(Mandatory)][string]$Modo,
    [int]$Segundos = 300,
    [string]$Exe = "D:\sombra-target-win\debug\sombra.exe",
    [string]$Datos = "D:\sombra-pruebas",
    [string]$Fase = ""
)
$ErrorActionPreference = "Stop"
if (-not (Test-Path $Exe)) { throw "No existe $Exe (compila antes con: cargo build)" }
New-Item -ItemType Directory -Force "$Datos\data" | Out-Null
$log = "$Datos\$Modo$Fase.log"
Remove-Item $log, "$log.out" -ErrorAction SilentlyContinue

# El proceso hijo hereda estas variables (solo las ve la copia de pruebas).
$env:SOMBRA_SECTEST = $Modo
$env:SOMBRA_DATA = "$Datos\data"
$env:RUST_LOG = "warn"
$env:SOMBRA_FASE = $Fase
$p = Start-Process -FilePath $Exe -PassThru -RedirectStandardError $log -RedirectStandardOutput "$log.out"

$fin = (Get-Date).AddSeconds($Segundos)
while ((Get-Date) -lt $fin -and -not $p.HasExited) {
    Start-Sleep -Seconds 3
    $t = Get-Content $log -Raw -ErrorAction SilentlyContinue
    if ($t -and $t.Contains("SECTEST $Modo fin")) { break }
}
if ($p.HasExited) { Write-Output "Sombra se ha cerrado sola (código $($p.ExitCode))" }
# Cerrar solo esta copia (y sus procesos del motor, que cuelgan de ella).
else { & taskkill /PID $p.Id /T /F | Out-Null }
Start-Sleep -Seconds 1
$t = Get-Content $log -Raw -ErrorAction SilentlyContinue
Get-Content $log -ErrorAction SilentlyContinue | Where-Object { $_ -match "SECTEST|panicked|ERROR" }
if (-not $t -or -not $t.Contains("SECTEST $Modo fin")) { Write-Output "FALLO: la prueba $Modo no ha llegado al final"; exit 1 }
if ($t.Contains("panicked")) { Write-Output "FALLO: Sombra se ha roto (panic)"; exit 1 }
