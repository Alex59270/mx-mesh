# Rejoue la mesure du profil de classe 0 sur émulateur Cortex-M4F (Renode nRF52840, #324).
# Hors scripts/ci.sh : requiert la cible Rust `thumbv7em-none-eabihf` et Docker (`antmicro/renode`).
# Usage : powershell -File scripts/mesures-mcu.ps1 [dossier_sortie]
# Variables : MX_CASES (ex. "8x20 12x20 64x1 64x20 256x20"), MX_SEED (1), MX_HEAP_BYTES (229376),
#   MX_RENODE_IMAGE (antmicro/renode:latest).
param(
    [string]$OutDir = "target/mesures/mcu"
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Set-Location $root

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
}

$seed = if ($env:MX_SEED) { $env:MX_SEED } else { "1" }
$heapBytes = if ($env:MX_HEAP_BYTES) { $env:MX_HEAP_BYTES } else { "229376" }
$renodeImage = if ($env:MX_RENODE_IMAGE) { $env:MX_RENODE_IMAGE } else { "antmicro/renode:latest" }
$casesRaw = if ($env:MX_CASES) { $env:MX_CASES } else { "8x20 11x20 12x20 13x20 64x1 64x20 256x1 256x20" }
$cases = $casesRaw -split '\s+' | Where-Object { $_ -ne '' }

New-Item -ItemType Directory -Force $OutDir | Out-Null
$outAbs = (Resolve-Path $OutDir).Path
$rescDir = (Resolve-Path (Join-Path $root "tools\mesure-mcu\renode")).Path
$summaryPath = Join-Path $outAbs "resultats.txt"

Write-Host "==> Construction de mcu-gen (hôte)"
& cargo build --release -q --manifest-path tools/mesure-mcu/Cargo.toml -p mcu-gen
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$mcuGen = Join-Path $root "tools\mesure-mcu\target\release\mcu-gen.exe"

$lines = New-Object System.Collections.Generic.List[string]
$lines.Add("## Mesure classe 0 sur émulateur Renode nRF52840 (Cortex-M4F, 1 Mo Flash, 256 Ko RAM)")
$lines.Add("seed=$seed heap_bytes=$heapBytes image=$renodeImage")
$lines.Add("")

foreach ($caseSpec in $cases) {
    if ($caseSpec -notmatch '^(\d+)x(\d+)$') {
        throw "Cas invalide '$caseSpec' (attendu ExO, ex. 64x20)"
    }
    $entities = $Matches[1]
    $ops = $Matches[2]
    $caseDir = Join-Path $outAbs $caseSpec
    New-Item -ItemType Directory -Force $caseDir | Out-Null

    Write-Host "`n==> Cas $caseSpec (seed=$seed)"
    $corpusPath = Join-Path $caseDir "corpus.bin"
    $genOut = & $mcuGen gen-corpus --entities $entities --ops $ops --seed $seed --out $corpusPath
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $corpusLen = (Get-Item $corpusPath).Length
    Write-Host "    $genOut"

    $env:MX_CORPUS_PATH = $corpusPath
    $env:MX_HEAP_BYTES = $heapBytes
    $buildLog = Join-Path $caseDir "build.log"
    $prevPref = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    & cargo build --release --manifest-path tools/mesure-mcu/firmware/Cargo.toml --target thumbv7em-none-eabihf *> $buildLog
    $buildCode = $LASTEXITCODE
    $ErrorActionPreference = $prevPref

    $lines.Add("### $caseSpec")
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

    $elfSrc = Join-Path $root "tools\mesure-mcu\firmware\target\thumbv7em-none-eabihf\release\mesure-mcu-firmware"
    $elfDst = Join-Path $caseDir "firmware.elf"
    Copy-Item -Force $elfSrc $elfDst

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

$lines.Add("fin : mesures mcu terminées")
$lines | Set-Content -Encoding UTF8 $summaryPath
Write-Host "`nRésultats écrits dans $summaryPath"
