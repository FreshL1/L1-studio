<#
  Publie une nouvelle version de L1 Weapon Studio sur GitHub Releases.
  Les clients la reçoivent automatiquement (pop-up au lancement de l'exe).

  Utilisation :
    .\release.ps1            -> compile, vérifie, publie la version de src-tauri\Cargo.toml
    .\release.ps1 -Draft     -> prépare la release en BROUILLON (invisible pour les clients)

  Tant qu'une release n'est pas publiée, aucun client ne la voit : on peut travailler
  sur une mise à jour (commits, push, brouillons) sans rien casser chez eux.
#>
param([switch]$Draft)
$ErrorActionPreference = 'Stop'
$Root = $PSScriptRoot
$Git = 'C:\Program Files\Git\cmd\git.exe'
$Repo = 'FreshL1/L1-studio'
$env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User') + ";$env:USERPROFILE\.cargo\bin"
Set-Location $Root

function Fail($m) { Write-Host "ARRET : $m" -ForegroundColor Red; exit 1 }

# 1. Version (Cargo.toml = seule source de vérité)
$cargo = Get-Content -Raw -Encoding utf8 'src-tauri\Cargo.toml'
if ($cargo -notmatch '(?m)^version\s*=\s*"(\d+)\.(\d+)\.(\d+)"') { Fail 'version introuvable dans Cargo.toml' }
$major = $Matches[1]; $tag = "v$major"
Write-Host "Version : $tag"

# 2. Sécurité : jamais de clé privée / générateur / config.json dans le dépôt
$bad = & $Git ls-files | Where-Object { $_ -match 'cle_privee|generateur|generator|\.key$|(^|/)config\.json$' }
if ($bad) { Fail "fichiers interdits dans le dépôt : $($bad -join ', ')" }

# 2b. Webhook Discord embarqué dans l'exe (config.json local, jamais commité, ou $env:L1_WEBHOOK)
$whOk = $env:L1_WEBHOOK -match '/api/webhooks/'
if (-not $whOk -and (Test-Path 'config.json')) { $whOk = ((Get-Content -Raw -Encoding utf8 'config.json') -match '"discord_webhook"\s*:\s*"[^"]*/api/webhooks/\d+/[A-Za-z0-9_-]{20,}"') -and -not ((Get-Content -Raw -Encoding utf8 'config.json') -match 'XXXX')) }
if (-not $whOk) { Fail 'mets ton vrai webhook Discord dans config.json ("discord_webhook") : sinon les exports des clients ne t''arrivent pas' }

# 3. Tout doit être commité et poussé (la release pointe sur main)
if (& $Git status --porcelain) { Fail 'des modifications ne sont pas commitées' }
& $Git fetch -q origin
if ((& $Git rev-parse HEAD) -ne (& $Git rev-parse origin/main)) { Fail 'main n''est pas poussé sur GitHub (git push)' }

# 4. Notes : le bloc « NOUVEAU EN VERSION N » en haut de LISEZMOI.txt
$lis = Get-Content -Raw -Encoding utf8 'LISEZMOI.txt'
$m = [regex]::Match($lis, "(?s)NOUVEAU EN VERSION $major\b.*?(?=\r?\nNOUVEAU EN VERSION |\z)")
if (-not $m.Success) { Fail "ajoute un bloc « NOUVEAU EN VERSION $major » en haut de LISEZMOI.txt" }
$notes = $m.Value.Trim()

# 5. Compilation
Push-Location src-tauri
cargo build --release
if ($LASTEXITCODE -ne 0) { Pop-Location; Fail 'la compilation a échoué' }
Pop-Location
$exe = Join-Path $Root 'src-tauri\target\release\L1WeaponStudio.exe'
$hash = (Get-FileHash -Algorithm SHA256 $exe).Hash.ToLower()
$shaFile = Join-Path $env:TEMP 'L1WeaponStudio.exe.sha256'
[IO.File]::WriteAllText($shaFile, "$hash  L1WeaponStudio.exe`n")
Write-Host "Exe : $([math]::Round((Get-Item $exe).Length/1MB,1)) Mo  sha256 $hash"

# 6. Jeton GitHub (celui déjà enregistré pour git push)
$cred = Join-Path $env:TEMP "l1cred_$PID.txt"
[IO.File]::WriteAllText($cred, "protocol=https`nhost=github.com`n`n")
$out = cmd /c "`"$Git`" credential fill < `"$cred`""
Remove-Item $cred -Force
$tok = ($out | Where-Object { $_ -like 'password=*' }) -replace '^password=', ''
if (-not $tok) { Fail 'pas d''identifiant GitHub enregistré (fais un git push une fois)' }
$h = @{ Authorization = "token $tok"; Accept = 'application/vnd.github+json'; 'User-Agent' = 'l1-release' }

try { Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/tags/$tag" -Headers $h | Out-Null; Fail "la release $tag existe déjà : augmente la version dans src-tauri\Cargo.toml" } catch { if ($_.Exception.Response.StatusCode.value__ -ne 404) { throw } }

# 7. Release créée en brouillon, fichiers envoyés, PUIS publiée :
#    les clients ne voient jamais une release incomplète.
$body = @{ tag_name = $tag; target_commitish = 'main'; name = "L1 Weapon Studio $tag"; body = $notes; draft = $true } | ConvertTo-Json
$rel = Invoke-RestMethod -Method Post -Uri "https://api.github.com/repos/$Repo/releases" -Headers $h -Body ([Text.Encoding]::UTF8.GetBytes($body)) -ContentType 'application/json; charset=utf-8'
$up = $rel.upload_url -replace '\{.*\}', ''
Invoke-RestMethod -Method Post -Uri "$($up)?name=L1WeaponStudio.exe" -Headers $h -InFile $exe -ContentType 'application/octet-stream' -TimeoutSec 900 | Out-Null
Invoke-RestMethod -Method Post -Uri "$($up)?name=L1WeaponStudio.exe.sha256" -Headers $h -InFile $shaFile -ContentType 'text/plain' | Out-Null
if (-not $Draft) {
    $rel = Invoke-RestMethod -Method Patch -Uri $rel.url -Headers $h -Body '{"draft":false}' -ContentType 'application/json'
    Write-Host "PUBLIEE : $($rel.html_url) — les clients la recevront au prochain lancement." -ForegroundColor Green
} else {
    Write-Host "BROUILLON prêt (invisible pour les clients) : publie-le sur GitHub quand tu veux." -ForegroundColor Yellow
}
