# CI locale (PowerShell) : même séquence que scripts/ci.sh.
# Usage : powershell -File scripts/ci.ps1
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
}

function Invoke-Step {
    param([Parameter(Mandatory)][string[]]$Arguments)
    Write-Host "`n==> cargo $($Arguments -join ' ')"
    & cargo @Arguments
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

$env:RUSTDOCFLAGS = '-D warnings'

# `mx-transport-zenoh` n'est pas compilé ici : scripts/ci-zenoh.sh le vérifie.
Invoke-Step @('fmt', '--all', '--check')
Invoke-Step @('fmt', '--manifest-path', 'fuzz/Cargo.toml', '--all', '--check')
Invoke-Step @('clippy', '--workspace', '--exclude', 'mx-transport-zenoh', '--all-targets', '--all-features', '--', '-D', 'warnings')
Invoke-Step @('check', '-p', 'mx-core', '-p', 'mx-ports', '-p', 'mx-crypto', '-p', 'mx-registry', '-p', 'mx-dag', '-p', 'mx-crdt', '-p', 'mx-metrics', '-p', 'mx-engine', '-p', 'mx-crypto-link', '--no-default-features')
Invoke-Step @('check', '--manifest-path', 'tools/mesure-alloc/Cargo.toml', '--locked')
Invoke-Step @('test', '--manifest-path', 'tools/mesure-alloc/Cargo.toml', '--locked')
# Les tests de la page lancent un Chrome ou un Edge sans fenêtre (tools/mx-console/README.md).
Invoke-Step @('fmt', '--manifest-path', 'tools/mx-console/Cargo.toml', '--check')
Invoke-Step @('clippy', '--manifest-path', 'tools/mx-console/Cargo.toml', '--all-targets', '--locked', '--', '-D', 'warnings')
Invoke-Step @('test', '--manifest-path', 'tools/mx-console/Cargo.toml', '--locked')
Invoke-Step @('check', '--manifest-path', 'fuzz/Cargo.toml', '--bins', '--locked')
# nextest lance les binaires de test en parallèle, mais pas les tests de documentation.
if (Get-Command cargo-nextest -ErrorAction SilentlyContinue) {
    Invoke-Step @('nextest', 'run', '--workspace', '--exclude', 'mx-transport-zenoh', '--all-features', '--no-fail-fast')
    Invoke-Step @('test', '--workspace', '--exclude', 'mx-transport-zenoh', '--all-features', '--doc')
} else {
    Invoke-Step @('test', '--workspace', '--exclude', 'mx-transport-zenoh', '--all-features')
}
# Le banc d'insertion va au bout : une mesure par cas, temps non jugés.
$env:MX_RUNS = '1'; $env:MX_MEASURES = '1'; $env:MX_FORM3_MEASURES = '1'
Invoke-Step @('test', '-p', 'mx-sim', '--all-features', '--bench', 'insertion')
Remove-Item Env:MX_RUNS, Env:MX_MEASURES, Env:MX_FORM3_MEASURES
Invoke-Step @('run', '-p', 'xtask', '--', 'check-deps')
Invoke-Step @('run', '-p', 'xtask', '--', 'check-core-lints')
Invoke-Step @('run', '-p', 'xtask', '--', 'check-hygiene')
Invoke-Step @('run', '-p', 'xtask', '--', 'check-docs')
Invoke-Step @('doc', '--workspace', '--exclude', 'mx-transport-zenoh', '--no-deps', '--all-features')
Invoke-Step @('run', '-p', 'xtask', '--', 'stamp-ci')

Write-Host "`nCI locale : OK"
