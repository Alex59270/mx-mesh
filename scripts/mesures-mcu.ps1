# Rejoue la mesure du profil de classe 0 sur émulateur Cortex-M4F (Renode nRF52840, #324).
# Hors scripts/ci.sh : requiert la cible Rust `thumbv7em-none-eabihf` et Docker (`antmicro/renode`).
# Usage : powershell -File scripts/mesures-mcu.ps1 [dossier_sortie]
# Grille du budget de recalcul (#409), puis `bash scripts/tableaux-mcu-409.sh <dossier>` :
#   $env:MX_CASES="8x20 12x20 16x14 20x12 24x10 32x7"; $env:MX_BUDGETS="1 2 4 8"; $env:MX_SEED="1 2 3"
# Variables : MX_CASES (ex. "8x20 12x20 64x1 64x20 256x20"), MX_SEED (1 ; ou une liste),
#   MX_BUDGETS (vide : `max_recalc_per_tick` de `class_0()`, firmware inchangé ; sinon liste de
#     budgets, un firmware par budget), MX_DETAIL (1 avec MX_BUDGETS, sinon 0 : une ligne EVENT par
#     événement de la révocation, feature `detail`), MX_HEAP_BYTES (229376),
#   MX_RENODE_IMAGE (antmicro/renode:latest),
#   MX_SANS (vide ; ligne de base seulement : "sha2", "icf" ou "sha2,icf" retire ces réglages),
#   CARGO_TARGET_DIR (dossier de construction de mcu-gen et du firmware).
param(
    [string]$OutDir = "target/mesures/mcu"
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Set-Location $root

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
}

$seedsRaw = if ($env:MX_SEED) { $env:MX_SEED } else { "1" }
$seeds = @($seedsRaw -split '\s+' | Where-Object { $_ -ne '' })
$budgetsRaw = if ($env:MX_BUDGETS) { $env:MX_BUDGETS } else { "" }
$budgets = @($budgetsRaw -split '\s+' | Where-Object { $_ -ne '' })
foreach ($b in $budgets) {
    if ($b -notmatch '^[1-9]\d*$') { throw "MX_BUDGETS : entier strictement positif attendu ($b)" }
}
$detail = if ($env:MX_DETAIL) { $env:MX_DETAIL } elseif ($budgets.Count) { "1" } else { "0" }
$featureArgs = if ($detail -eq "1") { @("--features", "detail") } else { @() }
$grid = $budgets.Count -or ($seeds.Count -gt 1)
# Seul MX_BUDGETS fixe le budget : une valeur héritée de l'appelant changerait le firmware.
Remove-Item -ErrorAction SilentlyContinue Env:MX_RECALC_BUDGET
if (-not $budgets.Count) { $budgets = @("class_0") }
$heapBytes = if ($env:MX_HEAP_BYTES) { $env:MX_HEAP_BYTES } else { "229376" }
$renodeImage = if ($env:MX_RENODE_IMAGE) { $env:MX_RENODE_IMAGE } else { "antmicro/renode:latest" }
$sans = if ($env:MX_SANS) { $env:MX_SANS } else { "" }
$casesRaw = if ($env:MX_CASES) { $env:MX_CASES } else { "8x20 11x20 12x20 13x20 64x1 64x20 256x1 256x20" }
$cases = $casesRaw -split '\s+' | Where-Object { $_ -ne '' }

New-Item -ItemType Directory -Force $OutDir | Out-Null
$outAbs = (Resolve-Path $OutDir).Path
$rescDir = (Resolve-Path (Join-Path $root "tools\mesure-mcu\renode")).Path
$summaryPath = Join-Path $outAbs "resultats.txt"

$hostTarget = Join-Path $root "tools\mesure-mcu\target"
$fwTarget = Join-Path $root "tools\mesure-mcu\firmware\target"
if ($env:CARGO_TARGET_DIR) {
    New-Item -ItemType Directory -Force $env:CARGO_TARGET_DIR | Out-Null
    $env:CARGO_TARGET_DIR = (Resolve-Path $env:CARGO_TARGET_DIR).Path
    $hostTarget = $env:CARGO_TARGET_DIR
    $fwTarget = $env:CARGO_TARGET_DIR
}

Write-Host "==> Construction de mcu-gen (hôte)"
& cargo build --release -q --manifest-path tools/mesure-mcu/Cargo.toml -p mcu-gen
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$mcuGen = Join-Path $hostTarget "release\mcu-gen.exe"

$lines = New-Object System.Collections.Generic.List[string]
$lines.Add("## Mesure classe 0 sur émulateur Renode nRF52840 (Cortex-M4F, 1 Mo Flash, 256 Ko RAM)")
$lines.Add("seed=$seedsRaw budgets=$($budgets -join ' ') heap_bytes=$heapBytes image=$renodeImage sans=$sans detail=$detail")
$lines.Add("")

foreach ($seed in $seeds) {
foreach ($caseSpec in $cases) {
foreach ($budget in $budgets) {
    if ($caseSpec -notmatch '^(\d+)x(\d+)$') {
        throw "Cas invalide '$caseSpec' (attendu ExO, ex. 64x20)"
    }
    $entities = $Matches[1]
    $ops = $Matches[2]
    $caseDir = Join-Path $outAbs $caseSpec
    $label = $caseSpec
    if ($grid) {
        $caseDir = Join-Path $outAbs "g$seed\$caseSpec\b$budget"
        $label = "$caseSpec budget=$budget seed=$seed"
    }
    New-Item -ItemType Directory -Force $caseDir | Out-Null

    Write-Host "`n==> Cas $caseSpec (seed=$seed, budget=$budget)"
    $corpusPath = Join-Path $caseDir "corpus.bin"
    $genOut = & $mcuGen gen-corpus --entities $entities --ops $ops --seed $seed --out $corpusPath
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $corpusLen = (Get-Item $corpusPath).Length
    Write-Host "    $genOut"

    $env:MX_CORPUS_PATH = $corpusPath
    $env:MX_HEAP_BYTES = $heapBytes
    if ($budget -ne "class_0") { $env:MX_RECALC_BUDGET = $budget }
    $buildLog = Join-Path $caseDir "build.log"
    $prevPref = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    # Construit depuis le dossier du firmware : Cargo ne lit sa configuration que là.
    $prevFlags = $env:RUSTFLAGS
    # Un espace : PowerShell supprime une variable mise à vide.
    if (($sans -split ',') -contains 'sha2') { $env:RUSTFLAGS = " " }
    Push-Location (Join-Path $root "tools\mesure-mcu\firmware")
    & cargo build --release --target thumbv7em-none-eabihf @featureArgs *> $buildLog
    $buildCode = $LASTEXITCODE
    Pop-Location
    $env:RUSTFLAGS = $prevFlags
    Remove-Item -ErrorAction SilentlyContinue Env:MX_RECALC_BUDGET
    $ErrorActionPreference = $prevPref

    $lines.Add("### $label")
    $lines.Add($genOut)

    if ($buildCode -ne 0) {
        $buildText = Get-Content $buildLog -Raw
        if ($buildText -match "region [`']FLASH[`']:?\s*overflowed") {
            $overflowMatch = [regex]::Match($buildText, "region [`']FLASH[`']:?\s*overflowed by (\d+) bytes")
            $overflowBytes = if ($overflowMatch.Success) { $overflowMatch.Groups[1].Value } else { "unknown" }
            $msg = "RESULT status=flash_overflow entities=$entities ops=$ops seed=$seed corpus_flash_bytes=$corpusLen overflow_bytes=$overflowBytes"
            Write-Host "    $msg"
            $lines.Add($msg)
            $lines.Add("")
            continue
        }
        Write-Error "Échec de compilation pour $caseSpec (voir $buildLog) :`n$buildText"
        exit $buildCode
    }

    $elfSrc = Join-Path $fwTarget "thumbv7em-none-eabihf\release\mesure-mcu-firmware"
    $elfDst = Join-Path $caseDir "firmware.elf"
    Copy-Item -Force $elfSrc $elfDst

    # Windows PowerShell supprime un argument vide : --sans seulement s'il a une valeur.
    $sansArgs = if ($sans) { @("--sans", $sans) } else { @() }
    $reglages = & $mcuGen elf-reglages --elf $elfDst @sansArgs
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Write-Host "    $reglages"
    $lines.Add($reglages)

    $elfOut = & $mcuGen elf-size --elf $elfDst
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Write-Host "    $elfOut"
    $lines.Add($elfOut)

    $uartLog = Join-Path $caseDir "uart.log"
    Remove-Item -ErrorAction SilentlyContinue $uartLog
    $renodeLog = Join-Path $caseDir "renode.log"
    $prevPref = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    & docker run --rm -v "${caseDir}:/work" -v "${rescDir}:/resc:ro" $renodeImage renode --disable-xwt --plain --console -e 'include @/resc/nrf52840.resc' *> $renodeLog
    $renodeCode = $LASTEXITCODE
    $ErrorActionPreference = $prevPref

    if (-not (Test-Path $uartLog)) {
        Write-Error "UART log manquant pour $caseSpec (exit=$renodeCode, voir $renodeLog)"
        exit 1
    }
    $uartLines = Get-Content $uartLog
    if (-not ($uartLines -contains "END_BENCH")) {
        Write-Error "END_BENCH absent pour $caseSpec (exit=$renodeCode, voir $uartLog et $renodeLog)"
        exit 1
    }
    foreach ($ul in $uartLines) {
        Write-Host "    $ul"
        $lines.Add($ul)
    }
    $lines.Add("")
}
}
}

$lines.Add("fin : mesures mcu terminées")
$lines | Set-Content -Encoding UTF8 $summaryPath
Write-Host "`nRésultats écrits dans $summaryPath"
