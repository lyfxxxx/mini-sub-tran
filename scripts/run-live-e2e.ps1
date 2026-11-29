param(
    [string]$Filter = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    $CargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
    if ((Test-Path $CargoBin) -and (-not ($env:PATH -split ';' | Where-Object { $_ -eq $CargoBin }))) {
        $env:PATH = "$CargoBin;$env:PATH"
    }

    $EnvFile = Join-Path $RepoRoot ".env.live.local"
    $ExampleFile = Join-Path $RepoRoot ".env.live.example"
    $EnvFileExists = Test-Path $EnvFile

    if ($EnvFileExists) {
        $lines = Get-Content -Path $EnvFile -Encoding UTF8
        foreach ($rawLine in $lines) {
            if ($null -eq $rawLine) { continue }
            $line = $rawLine.Trim()
            if ([string]::IsNullOrWhiteSpace($line) -or $line.StartsWith("#")) {
                continue
            }
            if ($line -match '^export\s+(.+)$') {
                $line = $Matches[1].TrimStart()
            }
            $eqIdx = $line.IndexOf('=')
            if ($eqIdx -le 0) {
                continue
            }
            $key = $line.Substring(0, $eqIdx).Trim()
            $rawVal = $line.Substring($eqIdx + 1).TrimStart()
            if ([string]::IsNullOrEmpty($key)) {
                continue
            }

            $inQuote = $null
            $justClosedQuote = $false
            $prevWasWs = $true
            $cutIdx = $rawVal.Length
            for ($i = 0; $i -lt $rawVal.Length; $i++) {
                $ch = $rawVal[$i]
                if ($null -ne $inQuote) {
                    if ($ch -eq $inQuote) {
                        $inQuote = $null
                        $justClosedQuote = $true
                        $prevWasWs = $false
                    }
                    continue
                }
                if (($ch -eq '#') -and ($prevWasWs -or $justClosedQuote)) {
                    $cutIdx = $i
                    break
                }
                if (($i -eq 0) -and (($ch -eq '"') -or ($ch -eq "'"))) {
                    $inQuote = $ch
                    $prevWasWs = $false
                }
                else {
                    $prevWasWs = [char]::IsWhiteSpace($ch)
                    if (-not $prevWasWs) {
                        $justClosedQuote = $false
                    }
                }
            }

            $val = $rawVal.Substring(0, $cutIdx).Trim()
            if (($val.Length -ge 2) -and (
                ($val.StartsWith('"') -and $val.EndsWith('"')) -or
                ($val.StartsWith("'") -and $val.EndsWith("'"))
            )) {
                $val = $val.Substring(1, $val.Length - 2)
            }

            $existing = [Environment]::GetEnvironmentVariable($key, "Process")
            if ([string]::IsNullOrWhiteSpace($existing)) {
                [Environment]::SetEnvironmentVariable($key, $val, "Process")
            }
        }
    }

    $requiredVars = @("LIVE_LLM_BASE_URL", "LIVE_LLM_API_KEY", "LIVE_LLM_MODEL")
    $missingVars = @()
    foreach ($varName in $requiredVars) {
        $val = [Environment]::GetEnvironmentVariable($varName, "Process")
        if ([string]::IsNullOrWhiteSpace($val)) {
            $missingVars += $varName
        }
    }

    if ($missingVars.Count -gt 0) {
        $missingJoined = $missingVars -join ", "
        if (-not $EnvFileExists) {
            Write-Host "[ERROR] Missing required environment variables: $missingJoined"
            Write-Host "        '.env.live.local' was not found."
            Write-Host "        Copy '.env.live.example' ($ExampleFile) to '.env.live.local' and fill in your LLM endpoint, API key, and model."
        }
        else {
            Write-Host "[ERROR] Missing or empty required variables in '.env.live.local': $missingJoined"
            Write-Host "        Check '.env.live.example' for required variable formats."
        }
        exit 1
    }

    $ArtifactsRoot = Join-Path $RepoRoot "target\live-e2e-artifacts"
    $ExistingDirs = @{}
    if (Test-Path $ArtifactsRoot) {
        Get-ChildItem -Path $ArtifactsRoot -Directory | ForEach-Object {
            $ExistingDirs[$_.FullName] = $true
        }
    }

    $cargoArgs = @("test", "-p", "mini-sub-core", "--test", "live_e2e")
    if (-not [string]::IsNullOrWhiteSpace($Filter)) {
        $cargoArgs += $Filter
    }
    $cargoArgs += @("--", "--ignored", "--nocapture")

    Write-Host "[INFO] Running live E2E suite (model=$($env:LIVE_LLM_MODEL), base_url=$($env:LIVE_LLM_BASE_URL))..."
    & cargo @cargoArgs
    $exitCode = $LASTEXITCODE
    if ($exitCode -ne 0) {
        Write-Host "[FAIL] Live E2E suite failed with exit code $exitCode"
        exit $exitCode
    }

    Write-Host ""
    Write-Host "[PASS] Live E2E suite completed."
    if (Test-Path $ArtifactsRoot) {
        $newDirs = Get-ChildItem -Path $ArtifactsRoot -Directory | Where-Object {
            -not $ExistingDirs.ContainsKey($_.FullName)
        } | Sort-Object LastWriteTime -Descending

        if (-not $newDirs) {
            $newDirs = Get-ChildItem -Path $ArtifactsRoot -Directory | Sort-Object LastWriteTime -Descending | Select-Object -First 2
        }

        foreach ($dir in $newDirs) {
            Write-Host "[ARTIFACT] Directory: $($dir.FullName)"
            $reportPath = Join-Path $dir.FullName "report.md"
            if (Test-Path $reportPath) {
                Write-Host "[REPORT]   $reportPath"
            }
        }
    }
    exit 0
}
finally {
    Pop-Location
}
