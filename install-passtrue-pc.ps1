# Cornice: PassTrue Windows PC companion bootstrap.
# Usage:
#   irm https://raw.githubusercontent.com/kekkodance/cornice/main/install-passtrue-pc.ps1 | iex
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    if (-not [Environment]::Is64BitOperatingSystem -or $env:OS -ne 'Windows_NT') {
        throw 'Run this installer on your 64-bit Windows PC.'
    }
    if (Get-Process -Name vrcompositor,vrserver,vrmonitor -ErrorAction SilentlyContinue) {
        throw 'Close SteamVR before installing PassTrue (PC companion).'
    }

    $repo = if ($env:CORNICE_REPO) { $env:CORNICE_REPO } else { 'kekkodance/cornice' }
    if ($repo -notmatch '^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$' -or $repo.Contains('..')) {
        throw "Invalid CORNICE_REPO: $repo"
    }
    $repoLower = $repo.ToLowerInvariant()
    $version = if ($env:CORNICE_VERSION) { $env:CORNICE_VERSION } else { 'latest' }
    $asset = 'cornice-passtrue-pc.zip'
    $expectedCatalogHash = $null

    $keygen = Get-Command ssh-keygen.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    $exe = if ($keygen) { $keygen.Source } else { "$env:ProgramFiles\Git\usr\bin\ssh-keygen.exe" }
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) {
        throw 'Install Windows OpenSSH Client or Git for Windows to verify the Cornice release.'
    }
    $releaseKey = 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKhRuaBErstr7/FpP35Zj9YblJwNzTdXsB58yvnuz+Zl'

    $tmp = Join-Path ([IO.Path]::GetTempPath()) "cornice-passtrue-$([guid]::NewGuid())"
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        Set-Content -LiteralPath "$tmp\allowed_signers" -Encoding ASCII -Value "cornice $releaseKey"

        $verifySig = {
            param([string]$Namespace, [string]$DataFile, [string]$SigFile)
            $verifyArgs = "-Y verify -f allowed_signers -I cornice -n $Namespace -s `"$SigFile`""
            $proc = Start-Process -FilePath $exe -ArgumentList $verifyArgs -WorkingDirectory $tmp `
                -RedirectStandardInput $DataFile -NoNewWindow -Wait -PassThru
            if ($proc.ExitCode -ne 0) {
                throw "Cornice Ed25519 signature verification failed ($Namespace)."
            }
        }

        if ($version -eq 'latest') {
            $channel = if ($env:CORNICE_CHANNEL) { $env:CORNICE_CHANNEL } else { 'stable' }
            if ($channel -ne 'stable' -and $channel -ne 'prerelease') {
                throw "Invalid CORNICE_CHANNEL: $channel"
            }
            $catFile = if ($channel -eq 'prerelease') { 'catalog-prerelease.json' } else { 'catalog.json' }
            $catBase = "https://raw.githubusercontent.com/$repoLower/main"
            $catStatus = $null
            try {
                Invoke-WebRequest -UseBasicParsing -Uri "$catBase/$catFile" -OutFile "$tmp\$catFile"
                $catStatus = 200
            } catch [System.Net.WebException] {
                if ($_.Exception.Response -and [int]$_.Exception.Response.StatusCode -eq 404) {
                    $catStatus = 404
                } else {
                    throw
                }
            }

            if ($catStatus -eq 200) {
                Invoke-WebRequest -UseBasicParsing -Uri "$catBase/$catFile.sig" -OutFile "$tmp\$catFile.sig"
                & $verifySig 'cornice-catalog' "$tmp\$catFile" "$tmp\$catFile.sig"
                $cat = Get-Content -LiteralPath "$tmp\$catFile" -Raw | ConvertFrom-Json
                if ([int]$cat.schema -ne 2 -or $cat.repo.ToLowerInvariant() -cne $repoLower -or $cat.channel -cne $channel) {
                    throw 'Signed catalog metadata mismatch.'
                }
                $pt = $cat.components.passtrue
                if (-not $pt -or -not $pt.tag) {
                    throw 'Signed catalog is missing PassTrue release metadata.'
                }
                $version = [string]$pt.tag
                if ($pt.pc_companion_artifact) { $asset = [string]$pt.pc_companion_artifact }
                if ($pt.pc_companion_sha256) { $expectedCatalogHash = ([string]$pt.pc_companion_sha256).ToUpperInvariant() }
            } else {
                $req = [System.Net.HttpWebRequest]::Create("https://github.com/$repoLower/releases/latest")
                $req.AllowAutoRedirect = $false
                $resp = $req.GetResponse()
                $loc = $resp.Headers['Location']
                $resp.Close()
                if ($loc -notmatch '/releases/tag/(v[A-Za-z0-9._-]+)$') {
                    throw "Could not resolve latest Cornice release for $repo."
                }
                $version = $Matches[1]
            }
        }

        if ($version -notmatch '^(?:[a-z][a-z0-9-]*-)?v[0-9][A-Za-z0-9._-]*$' -or $version.Contains('..')) {
            throw "Invalid CORNICE_VERSION: $version"
        }
        if ($asset -notmatch '^[A-Za-z0-9._-]+$' -or $asset.Contains('..')) {
            throw "Invalid asset name: $asset"
        }

        $base = "https://github.com/$repoLower/releases/download/$version"
        Write-Host "[cornice] Downloading PassTrue PC companion ($repoLower @ $version)..."
        Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS.txt" -OutFile "$tmp\SHA256SUMS.txt"
        Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS.txt.sig" -OutFile "$tmp\SHA256SUMS.txt.sig"

        # Verify the original bytes. PowerShell text pipelines can change line endings.
        & $verifySig 'cornice-release' "$tmp\SHA256SUMS.txt" "$tmp\SHA256SUMS.txt.sig"
        $header = Get-Content -LiteralPath "$tmp\SHA256SUMS.txt" -TotalCount 1
        if ($header -cne "# cornice $repoLower $version") {
            throw 'Signed checksums belong to a different repository or version.'
        }
        $pattern = '^([a-fA-F0-9]{64}) [ *]' + [regex]::Escape($asset) + '$'
        $lines = @(Get-Content -LiteralPath "$tmp\SHA256SUMS.txt" | Where-Object { $_ -cmatch $pattern })
        if ($lines.Count -ne 1) { throw 'Missing or ambiguous PassTrue Windows checksum in SHA256SUMS.txt.' }

        $hash = $lines[0].Substring(0, 64).ToUpperInvariant()
        if ($expectedCatalogHash -and $hash -cne $expectedCatalogHash) {
            throw 'PassTrue Windows checksum in SHA256SUMS.txt does not match signed catalog.'
        }
        Invoke-WebRequest -UseBasicParsing -Uri "$base/$asset" -OutFile "$tmp\$asset"
        if ((Get-FileHash -LiteralPath "$tmp\$asset" -Algorithm SHA256).Hash.ToUpperInvariant() -ne $hash) {
            throw 'PassTrue Windows download failed SHA-256 verification.'
        }
        $kit = Join-Path $tmp 'package'
        Expand-Archive -LiteralPath "$tmp\$asset" -DestinationPath $kit
        $installer = [scriptblock]::Create([IO.File]::ReadAllText("$kit\install.ps1"))
        & $installer -PackageDir $kit
    } finally {
        Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }
}
