$ErrorActionPreference = "Stop"

function Main {
    $Repo = if ($env:FORAGER_RELEASE_REPO) { $env:FORAGER_RELEASE_REPO } else { "systematic-long-short/openforage" }
    $ForagerRoot = if ($env:FORAGER_INSTALL_ROOT) { $env:FORAGER_INSTALL_ROOT } else { Join-Path $HOME ".forager" }
    $InstallDir = if ($env:FORAGER_INSTALL_DIR) { $env:FORAGER_INSTALL_DIR } else { Join-Path $ForagerRoot "bin" }
    $ReleasesDir = Join-Path $ForagerRoot "releases"
    $CurrentDir = Join-Path $ForagerRoot "current"
    $VenvDir = if ($env:FORAGER_VENV_DIR) { $env:FORAGER_VENV_DIR } else { Join-Path $ForagerRoot "venv" }
    $BaseUrl = if ($env:FORAGER_DOWNLOAD_BASE) { $env:FORAGER_DOWNLOAD_BASE } else { "https://github.com/$Repo/releases/latest/download" }
    $Asset = "forager-windows-x86_64.zip"
    $Dest = Join-Path $InstallDir "forager.exe"

    $Tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("forager-install-" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $Tmp | Out-Null
    try {
        $SumsPath = Join-Path $Tmp "SHA256SUMS"
        Invoke-WebRequest -UseBasicParsing -Uri "$BaseUrl/SHA256SUMS" -OutFile $SumsPath

        $Expected = $null
        foreach ($Line in Get-Content $SumsPath) {
            $Parts = $Line.Trim() -split "\s+"
            if ($Parts.Length -ge 2 -and ($Parts[1] -eq $Asset -or $Parts[1] -eq "*$Asset")) {
                $Candidate = $Parts[0].ToLowerInvariant()
                if ($Candidate -match '^[0-9a-f]{64}$') {
                    $Expected = $Candidate
                    break
                }
            }
        }
        if (-not $Expected) {
            throw "SHA256SUMS has no valid SHA-256 entry for $Asset"
        }

        $StampFile = Join-Path $CurrentDir ".archive-sha256"
        $VenvPy = Join-Path $VenvDir "Scripts\python.exe"
        if ((Test-Path $Dest) -and (Test-Path (Join-Path $InstallDir "forager-daemon.exe")) -and (Test-Path (Join-Path $InstallDir "forager-supervisor.exe")) -and (Test-Path $StampFile)) {
            $CurrentSha = (Get-Content $StampFile -Raw).Trim().ToLowerInvariant()
            if ($CurrentSha -eq $Expected) {
                if ($env:FORAGER_SKIP_PYTHON_SETUP -eq "1") {
                    Write-Host "Everything is current."
                    return
                }
                if (Test-Path $VenvPy) {
                    & $VenvPy -c "import openforage, forager_runtime" 2>$null
                    if ($LASTEXITCODE -eq 0) {
                        Write-Host "Everything is current."
                        return
                    }
                }
            }
        }

        Write-Host "Downloading $Asset..."
        $ArchivePath = Join-Path $Tmp $Asset
        Invoke-WebRequest -UseBasicParsing -Uri "$BaseUrl/$Asset" -OutFile $ArchivePath
        $Observed = (Get-FileHash -Algorithm SHA256 -Path $ArchivePath).Hash.ToLowerInvariant()
        if ($Observed -ne $Expected) {
            throw "SHA-256 mismatch for ${Asset}: expected $Expected, got $Observed"
        }

        if ($env:FORAGER_VERIFY_ATTESTATION -eq "1") {
            $Gh = Get-Command gh -ErrorAction SilentlyContinue
            if (-not $Gh) {
                throw "FORAGER_VERIFY_ATTESTATION=1 requires GitHub CLI (gh) on PATH."
            }
            & gh attestation verify $ArchivePath --repo $Repo | Out-Null
            if ($LASTEXITCODE -ne 0) {
                throw "SLSA v1.0 attestation verification failed for $Asset; refusing install."
            }
            Write-Host "Verified SLSA v1.0 provenance attestation."
        }

        $ShortSha = $Expected.Substring(0, 12)
        $StageDir = Join-Path $Tmp "stage-$ShortSha"
        Expand-Archive -Path $ArchivePath -DestinationPath $StageDir -Force

        $Required = @(
            "bin\forager.exe",
            "bin\forager-daemon.exe",
            "bin\forager-supervisor.exe",
            "commands.json",
            "runtime\pyproject.toml"
        )
        foreach ($Rel in $Required) {
            if (-not (Test-Path (Join-Path $StageDir $Rel))) {
                throw "Archive $Asset is missing required file $Rel; refusing partial install."
            }
        }
        Set-Content -Path (Join-Path $StageDir ".archive-sha256") -Value $Expected -Encoding Ascii

        if ($env:FORAGER_SKIP_PYTHON_SETUP -ne "1") {
            $BootstrapPy = if ($env:FORAGER_BOOTSTRAP_PYTHON) { $env:FORAGER_BOOTSTRAP_PYTHON } else { $null }
            if (-not $BootstrapPy) {
                foreach ($Cand in @("python", "python3", "py")) {
                    $Cmd = Get-Command $Cand -ErrorAction SilentlyContinue
                    if ($Cmd) {
                        & $Cmd.Source -c "import sys; raise SystemExit(0 if sys.version_info >= (3, 11) else 1)" 2>$null
                        if ($LASTEXITCODE -eq 0) {
                            $BootstrapPy = $Cmd.Source
                            break
                        }
                    }
                }
            }
            if (-not $BootstrapPy) {
                throw "Python 3.11+ is required to install the Forager runtime and openforage library."
            }
            New-Item -ItemType Directory -Force -Path $ForagerRoot | Out-Null
            $VenvStage = Join-Path $ForagerRoot ("venv.staging." + $PID)
            if (Test-Path $VenvStage) { Remove-Item -Recurse -Force $VenvStage }
            & $BootstrapPy -m venv $VenvStage
            if ($LASTEXITCODE -ne 0) {
                Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $VenvStage
                throw "Failed to create Python virtual environment."
            }
            $StagePy = Join-Path $VenvStage "Scripts\python.exe"
            $PipArgs = @("-m", "pip", "install", "--quiet", "--disable-pip-version-check", "--no-input")
            if ($env:FORAGER_PYPI_INDEX_URL) {
                $PipArgs += @("--index-url", $env:FORAGER_PYPI_INDEX_URL)
            }
            $PipArgs += (Join-Path $StageDir "runtime")
            & $StagePy @PipArgs
            if ($LASTEXITCODE -ne 0) {
                Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $VenvStage
                throw "Failed to install Forager Python runtime and openforage library; no binaries were activated."
            }
            & $StagePy -c "import openforage, forager_runtime, forager_skills" 2>$null
            if ($LASTEXITCODE -ne 0) {
                Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $VenvStage
                throw "Post-install Python verification failed; no binaries were activated."
            }
            if (Test-Path $VenvDir) {
                $VenvOld = Join-Path $ForagerRoot ("venv.old." + $PID)
                if (Test-Path $VenvOld) { Remove-Item -Recurse -Force $VenvOld }
                Move-Item -Force -Path $VenvDir -Destination $VenvOld
                Move-Item -Force -Path $VenvStage -Destination $VenvDir
                Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $VenvOld
            } else {
                Move-Item -Force -Path $VenvStage -Destination $VenvDir
            }
        }

        New-Item -ItemType Directory -Force -Path $ReleasesDir | Out-Null
        New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
        $ReleaseTarget = Join-Path $ReleasesDir $ShortSha
        if (Test-Path $ReleaseTarget) { Remove-Item -Recurse -Force $ReleaseTarget }
        Copy-Item -Recurse -Force -Path $StageDir -Destination $ReleaseTarget
        if (Test-Path $CurrentDir) { Remove-Item -Recurse -Force $CurrentDir }
        Copy-Item -Recurse -Force -Path $ReleaseTarget -Destination $CurrentDir

        foreach ($BinName in @("forager.exe", "forager-daemon.exe", "forager-supervisor.exe")) {
            $TmpDest = Join-Path $InstallDir (".$BinName.tmp")
            Copy-Item -Force -Path (Join-Path $CurrentDir "bin\$BinName") -Destination $TmpDest
            Move-Item -Force -Path $TmpDest -Destination (Join-Path $InstallDir $BinName)
        }
        $TmpCmd = Join-Path $InstallDir ".commands.json.tmp"
        Copy-Item -Force -Path (Join-Path $CurrentDir "commands.json") -Destination $TmpCmd
        Move-Item -Force -Path $TmpCmd -Destination (Join-Path $InstallDir "commands.json")
        if (Test-Path (Join-Path $CurrentDir "tools.json")) {
            $TmpTools = Join-Path $InstallDir ".tools.json.tmp"
            Copy-Item -Force -Path (Join-Path $CurrentDir "tools.json") -Destination $TmpTools
            Move-Item -Force -Path $TmpTools -Destination (Join-Path $InstallDir "tools.json")
        }

        $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
        $Parts = if ($UserPath) { $UserPath -split ";" } else { @() }
        if ($Parts -notcontains $InstallDir) {
            $NewPath = if ($UserPath) { "$InstallDir;$UserPath" } else { $InstallDir }
            [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
            Write-Host "Added $InstallDir to your user PATH (new shells)."
        }

        $Existing = Get-Command forager -ErrorAction SilentlyContinue
        if ($Existing -and ($Existing.Source -ne $Dest)) {
            Write-Warning "Another forager is earlier on PATH: $($Existing.Source) (installed: $Dest)"
        }

        Write-Host "Installed forager.exe, forager-daemon.exe, forager-supervisor.exe, and Python runtime into $ForagerRoot"
        Write-Host "Next: open a new terminal and run forager"
        Write-Host 'or, in this shell: $HOME\.forager\bin\forager.exe start --headless --accept-terms'
        Write-Host ""
        Write-Host 'To remove: delete $HOME\.forager and remove $HOME\.forager\bin from your user PATH.'
        Write-Host 'Your wallet ($HOME\.openforage\data\wallet.key) and data stay until you delete them.'
    } finally {
        Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $Tmp
    }
}

Main
