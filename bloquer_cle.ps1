<#
  Bloque (ou débloque) une clé L1 Weapon Studio chez le client, à distance.
    .\bloquer_cle.ps1 a1b2c3              -> bloque la clé n° a1b2c3
    .\bloquer_cle.ps1 a1b2c3 -Debloquer   -> la débloque
  Le n° de clé est affiché dans chaque message Discord (« cle n° »).
  L'appli du client relit la liste au lancement puis toutes les 2 heures.
#>
param([Parameter(Mandatory = $true)][string]$Id, [switch]$Debloquer)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$Git = 'C:\Program Files\Git\cmd\git.exe'
$Id = $Id.Trim().ToLower()
if ($Id -notmatch '^[0-9a-f]{6}$') { Write-Host "ARRET : un n° de clé fait 6 caractères (0-9, a-f), ex : a1b2c3" -ForegroundColor Red; exit 1 }
$f = Join-Path $PSScriptRoot 'revoked.txt'
$lines = @(Get-Content -Encoding utf8 $f)
$has = $lines | Where-Object { ($_ -split '#')[0].Trim().ToLower() -eq $Id }
if ($Debloquer) {
    if (-not $has) { Write-Host "La clé $Id n'est pas bloquée." -ForegroundColor Yellow; exit 0 }
    $lines = $lines | Where-Object { ($_ -split '#')[0].Trim().ToLower() -ne $Id }
    $msg = "Débloque la clé $Id"
} else {
    if ($has) { Write-Host "La clé $Id est déjà bloquée." -ForegroundColor Yellow; exit 0 }
    $lines += "$Id  # bloquée le $(Get-Date -Format 'dd/MM/yyyy')"
    $msg = "Bloque la clé $Id"
}
[IO.File]::WriteAllText($f, (($lines -join "`n") + "`n"), (New-Object Text.UTF8Encoding $false))
& $Git add revoked.txt
& $Git commit -q -m $msg
& $Git push -q origin main
if ($LASTEXITCODE -ne 0) { Write-Host "ARRET : le push vers GitHub a échoué." -ForegroundColor Red; exit 1 }
Write-Host "$msg : fait. Effet chez le client à son prochain lancement (ou sous 2 h)." -ForegroundColor Green