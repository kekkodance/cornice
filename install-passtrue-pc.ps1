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
    $version = if ($env:CORNICE_VERSION) { $env:CORNICE_VERSION } else { 'latest' }
    if ($version -eq 'latest') {
        $req = [System.Net.HttpWebRequest]::Create("https://github.com/$repo/releases/latest")
        $req.AllowAutoRedirect = $false
        $resp = $req.GetResponse()
        $loc = $resp.Headers['Location']
        $resp.Close()
        if ($loc -notmatch '/releases/tag/(v[A-Za-z0-9._-]+)$') {
            throw "Could not resolve latest Cornice release for $repo."
        }
        $version = $Matches[1]
    }
    if ($version -notmatch '^v[A-Za-z0-9._-]+$' -or $version.Contains('..')) {
        throw "Invalid CORNICE_VERSION: $version"
    }

    $base = "https://github.com/$repo/releases/download/$version"
    $asset = 'cornice-passtrue-pc.zip'
    $tmp = Join-Path ([IO.Path]::GetTempPath()) "cornice-passtrue-$([guid]::NewGuid())"
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        Write-Host "[cornice] Downloading PassTrue PC companion ($repo @ $version)..."
        Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS.txt" -OutFile "$tmp\SHA256SUMS.txt"
        Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS.txt.sig" -OutFile "$tmp\SHA256SUMS.txt.sig"

        # Verify the original bytes. PowerShell text pipelines can change line endings.
        $keygen = Get-Command ssh-keygen.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        $exe = if ($keygen) { $keygen.Source } else { "$env:ProgramFiles\Git\usr\bin\ssh-keygen.exe" }
        if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) {
            throw 'Install Windows OpenSSH Client or Git for Windows to verify the Cornice release.'
        }
        $releaseKey = 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKhRuaBErstr7/FpP35Zj9YblJwNzTdXsB58yvnuz+Zl'
        Set-Content -LiteralPath "$tmp\allowed_signers" -Encoding ASCII -Value "cornice $releaseKey"
        $verifyArgs = '-Y verify -f allowed_signers -I cornice -n cornice-release -s SHA256SUMS.txt.sig'
        $verify = Start-Process -FilePath $exe -ArgumentList $verifyArgs -WorkingDirectory $tmp `
            -RedirectStandardInput "$tmp\SHA256SUMS.txt" -NoNewWindow -Wait -PassThru
        if ($verify.ExitCode -ne 0) { throw 'Cornice release signature verification failed.' }
        $header = Get-Content -LiteralPath "$tmp\SHA256SUMS.txt" -TotalCount 1
        if ($header -cne "# cornice $($repo.ToLowerInvariant()) $version") {
            throw 'Signed checksums belong to a different repository or version.'
        }
        $pattern = '^([a-fA-F0-9]{64}) [ *]' + [regex]::Escape($asset) + '$'
        $lines = @(Get-Content -LiteralPath "$tmp\SHA256SUMS.txt" | Where-Object { $_ -cmatch $pattern })
        if ($lines.Count -ne 1) { throw 'Missing or ambiguous PassTrue Windows checksum in SHA256SUMS.txt.' }

        $hash = $lines[0].Substring(0, 64).ToUpperInvariant()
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
