param(
    [string]$Remote = $env:UNIPN_FUZZ_REMOTE,
    [string]$RemoteDir = $(if ($env:UNIPN_FUZZ_DIR) { $env:UNIPN_FUZZ_DIR } else { '~/unipn-fuzz' }),
    [string[]]$Targets = @('fuzz_xml', 'fuzz_codecs', 'fuzz_universal_engines', 'fuzz_schema_generics'),
    [int]$Seconds = 30,
    [int]$Jobs = 8,
    [switch]$IncludeProptest,
    [int]$ProptestCases = 2048,
    [switch]$NoCargoProxy
)

$ErrorActionPreference = 'Stop'

if ([string]::IsNullOrWhiteSpace($Remote)) {
    Write-Error "Missing remote host. Usage: .\fuzz\run_remote.ps1 -Remote user@linux-host [-RemoteDir ~/unipn-fuzz] [-Seconds 30] [-Jobs 8] [-IncludeProptest] [-ProptestCases 2048] (or set `$env:UNIPN_FUZZ_REMOTE)."
    exit 2
}
if ($Remote -notmatch '^[A-Za-z0-9._@-]+$') {
    Write-Error "Invalid -Remote value '$Remote'."
    exit 2
}
if ($RemoteDir -notmatch '^[~/A-Za-z0-9._-]+$' -or $RemoteDir.Contains('..')) {
    Write-Error "Invalid -RemoteDir value '$RemoteDir'. Use a simple path without whitespace, '..', or shell metacharacters."
    exit 2
}
if ($Seconds -lt 1) {
    Write-Error "-Seconds must be >= 1."
    exit 2
}
if ($Jobs -lt 1) {
    Write-Error "-Jobs must be >= 1."
    exit 2
}
if ($ProptestCases -lt 1) {
    Write-Error "-ProptestCases must be >= 1."
    exit 2
}
foreach ($t in $Targets) {
    if ($t -notmatch '^[a-z0-9_]+$') {
        Write-Error "Invalid target name '$t'. Expected lowercase alphanumeric/underscore characters."
        exit 2
    }
}

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$TmpTar = Join-Path ([System.IO.Path]::GetTempPath()) ("unipn-fuzz-" + [Guid]::NewGuid().ToString('N') + ".tar.gz")
$TargetsJoined = ($Targets -join ' ')
$RunProptestFlag = if ($IncludeProptest) { '1' } else { '0' }
$NoCargoProxyFlag = if ($NoCargoProxy) { '1' } else { '0' }

try {
    Write-Host "[remote-fuzz] Packing UniPN sources from $RepoRoot ..."
    & tar -czf $TmpTar -C $RepoRoot Cargo.toml src tests examples fuzz/Cargo.toml fuzz/fuzz_targets
    if ($LASTEXITCODE -ne 0) {
        throw "tar failed with exit code $LASTEXITCODE"
    }

    Write-Host "[remote-fuzz] Preparing $Remote`:$RemoteDir ..."
    $PrepCmd = @"
set -eu
REMOTE_DIR='$RemoteDir'
case "`$REMOTE_DIR" in
    '~/'*) REMOTE_DIR="`$HOME/`${REMOTE_DIR#'~/'}" ;;
    '~') REMOTE_DIR="`$HOME" ;;
esac
mkdir -p "`$REMOTE_DIR"
printf '%s\n' "`$REMOTE_DIR"
"@ -replace "`r`n", "`n"
    $ResolvedDir = ($PrepCmd | & ssh -T -o BatchMode=yes $Remote "tr -d '\r' | sh").Trim()
    if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($ResolvedDir)) {
        throw "ssh mkdir failed with exit code $LASTEXITCODE"
    }

    & scp -q $TmpTar "${Remote}:${ResolvedDir}/.sync.tar.gz"
    if ($LASTEXITCODE -ne 0) {
        throw "scp failed with exit code $LASTEXITCODE"
    }

    Write-Host "[remote-fuzz] Running on $Remote (dir=$ResolvedDir, targets=$TargetsJoined, seconds=$Seconds, jobs=$Jobs, proptest=$RunProptestFlag) ..."
    $RemoteScript = @"
set -eu
export PATH="`$HOME/.cargo/bin:`$PATH"
if [ '$NoCargoProxyFlag' = '1' ]; then
    export CARGO_HTTP_PROXY=""
fi

cd '$ResolvedDir'
rm -rf src tests examples fuzz/fuzz_targets
tar -xzf .sync.tar.gz
rm -f .sync.tar.gz

if ! command -v cargo-fuzz >/dev/null 2>&1; then
    echo "[remote-fuzz] Installing cargo-fuzz --locked ..."
    cargo install cargo-fuzz --locked
fi

if [ '$RunProptestFlag' = '1' ]; then
    echo "[remote-fuzz] Running proptest suites with PROPTEST_CASES=$ProptestCases ..."
    PROPTEST_CASES=$ProptestCases cargo test --all-features --test prop_algorithms --test prop_codecs_and_degradation
fi

cd fuzz
echo "[remote-fuzz] Building fuzz targets ..."
cargo +nightly fuzz build

for target in $TargetsJoined; do
    echo "[remote-fuzz] Fuzzing `$target (seconds=$Seconds, jobs=$Jobs) ..."
    rm -f fuzz-*.log
    mkdir -p "corpus/`$target"
    if [ '$Jobs' -le 1 ]; then
        cargo +nightly fuzz run "`$target" -- -max_total_time='$Seconds'
    else
        cargo +nightly fuzz run "`$target" -- -max_total_time='$Seconds' -jobs='$Jobs' -workers='$Jobs'
        echo "[remote-fuzz] Summary for `$target:"
        if ls fuzz-*.log >/dev/null 2>&1; then
            grep -E '^(Done [0-9]+ runs|#[0-9]+[[:space:]]+(DONE|INITED)|SUMMARY:)' fuzz-*.log | tail -n 20 || true
            total_runs=`$(awk '/^Done [0-9]+ runs/ { sum += `$2 } END { print sum + 0 }' fuzz-*.log)
            echo "[remote-fuzz] Total runs across $Jobs workers for `$target: `$total_runs"
        fi
        rm -f fuzz-*.log
    fi
    if [ -d "artifacts/`$target" ] && [ -n "`$(ls -A "artifacts/`$target" 2>/dev/null || true)" ]; then
        echo "[remote-fuzz] ERROR: crash/artifact files present under $ResolvedDir/fuzz/artifacts/`$target:" >&2
        ls -la "artifacts/`$target" >&2
        exit 1
    fi
done

echo "[remote-fuzz] All requested targets completed cleanly."
"@ -replace "`r`n", "`n"
    $RemoteScript | & ssh -T -o BatchMode=yes $Remote "tr -d '\r' | sh"
    if ($LASTEXITCODE -ne 0) {
        throw "remote fuzz execution failed with exit code $LASTEXITCODE"
    }
}
finally {
    if (Test-Path $TmpTar) {
        Remove-Item -Force $TmpTar -ErrorAction SilentlyContinue
    }
}
