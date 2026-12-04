param(
    [ValidateSet("1", "2", "3", "all")]
    [string]$Phase = "1",

    [ValidateSet("fast", "full")]
    [string]$Mode = "full"
)

$ErrorActionPreference = "Continue"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    $CargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
    if ((Test-Path $CargoBin) -and (-not ($env:PATH -split ';' | Where-Object { $_ -eq $CargoBin }))) {
        $env:PATH = "$CargoBin;$env:PATH"
    }

    function Invoke-GateStep {
        param(
            [string]$Name,
            [scriptblock]$Command
        )
        $errBefore = $Error.Count
        $global:LASTEXITCODE = $null
        $ok = $false
        try {
            & $Command
            $ok = $?
        }
        catch {
            Write-Host "[FAIL] $Name ($($_.Exception.Message))"
            exit 1
        }
        $exitCode = $LASTEXITCODE
        if (-not $ok -or ($null -eq $exitCode) -or ($exitCode -ne 0) -or ($Error.Count -gt $errBefore)) {
            $codeToExit = if (($null -eq $exitCode) -or ($exitCode -eq 0)) { 1 } else { $exitCode }
            Write-Host "[FAIL] $Name (exit code $codeToExit)"
            exit $codeToExit
        }
        Write-Host "[PASS] $Name"
    }

    function Assert-CoreZeroTauriDep {
        $errBefore = $Error.Count
        $global:LASTEXITCODE = $null
        $ok = $false
        $treeLines = @()
        try {
            $treeLines = & cargo tree -p mini-sub-core
            $ok = $?
        }
        catch {
            Write-Host "[FAIL] G1-1 core-zero-tauri-dep ($($_.Exception.Message))"
            exit 1
        }
        $exitCode = $LASTEXITCODE
        if (-not $ok -or ($null -eq $exitCode) -or ($exitCode -ne 0) -or ($Error.Count -gt $errBefore)) {
            $codeToExit = if (($null -eq $exitCode) -or ($exitCode -eq 0)) { 1 } else { $exitCode }
            Write-Host "[FAIL] G1-1 core-zero-tauri-dep (cargo tree exited with $codeToExit)"
            exit $codeToExit
        }

        $crateLines = $treeLines | ForEach-Object { ($_ -as [string]) -replace '\s+\([^)]+\)$', '' }
        $tauriHits = $crateLines | Where-Object { $_ -match '(?i)\btauri(-|\b)' }
        if ($tauriHits) {
            Write-Host "[FAIL] G1-1 core-zero-tauri-dep: forbidden tauri dependency detected:"
            $tauriHits | ForEach-Object { Write-Host "  $_" }
            exit 1
        }
        Write-Host "[PASS] G1-1 core-zero-tauri-dep"
    }

    function Invoke-Phase1 {
        param(
            [switch]$WithFakeWhisper
        )
        Assert-CoreZeroTauriDep
        Invoke-GateStep "cargo fmt --check" { & cargo fmt --all -- --check }
        Invoke-GateStep "cargo clippy" { & cargo clippy --workspace --all-targets -- -D warnings }
        if ($WithFakeWhisper) {
            Invoke-GateStep "cargo build -p fake-whisper" { & cargo build -p fake-whisper }
        }
        Invoke-GateStep "cargo test -p mini-sub-core" { & cargo test -p mini-sub-core }
    }

    function Invoke-Phase2 {
        Invoke-GateStep "gate_phase2_pipeline" { & cargo test -p mini-sub-core --test gate_phase2_pipeline }
    }

    function Invoke-Phase3 {
        Invoke-GateStep "G3-1 specta & app tests" { & cargo test -p mini-sub-tran-app }
        Invoke-GateStep "G3-UI check:ui" { & pnpm.cmd check:ui }
        Invoke-GateStep "G3-WF check:workflow" { & pnpm.cmd check:workflow }
        Invoke-GateStep "pnpm typecheck" { & pnpm.cmd typecheck }
        Invoke-GateStep "pnpm test:unit" { & pnpm.cmd test:unit }
        Invoke-GateStep "pnpm test:e2e" { & pnpm.cmd test:e2e }
        Invoke-GateStep "pnpm build" { & pnpm.cmd build }
    }

    function Invoke-PhaseAll {
        Invoke-GateStep "G4-1 verify-manifest" { & node scripts/verify-manifest.mjs assets/manifest.example.json }
        foreach ($licenseFile in @("LICENSES/GPL-2.0.txt", "LICENSES/THIRD_PARTY_LICENSES.md")) {
            if (-not (Test-Path $licenseFile) -or ((Get-Item $licenseFile).Length -eq 0)) {
                Write-Host "[FAIL] G4-2 license-check: $licenseFile missing or empty"
                exit 1
            }
        }
        Write-Host "[PASS] G4-2 license-check (GPL-2.0.txt + THIRD_PARTY_LICENSES.md)"
        Invoke-GateStep "cargo check --workspace --all-targets" { & cargo check --workspace --all-targets }
    }

    if ($Mode -eq "fast") {
        Assert-CoreZeroTauriDep
        Invoke-GateStep "cargo test --lib" { & cargo test -p mini-sub-core --lib }
        if (Test-Path "package.json") {
            Invoke-GateStep "G3-UI check:ui" { & pnpm.cmd check:ui }
            Invoke-GateStep "G3-WF check:workflow" { & pnpm.cmd check:workflow }
            Invoke-GateStep "pnpm test:unit" { & pnpm.cmd test:unit }
        }
        exit 0
    }

    switch ($Phase) {
        "1" {
            Invoke-Phase1
        }
        "2" {
            Invoke-Phase1 -WithFakeWhisper
            Invoke-Phase2
        }
        "3" {
            Invoke-Phase1 -WithFakeWhisper
            Invoke-Phase2
            Invoke-Phase3
        }
        "all" {
            Invoke-Phase1 -WithFakeWhisper
            Invoke-Phase2
            Invoke-Phase3
            Invoke-PhaseAll
        }
    }
    exit 0
}
finally {
    Pop-Location
}
