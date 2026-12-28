#!/bin/sh
set -eu

# Usage:
#   UNIPN_FUZZ_REMOTE=user@linux-host ./fuzz/run_remote.sh [seconds] [jobs] [target...]
#   ./fuzz/run_remote.sh user@linux-host [seconds] [jobs] [target...]
# Optional environment variables:
#   UNIPN_FUZZ_DIR      Remote working directory (default: ~/unipn-fuzz)
#   INCLUDE_PROPTEST=1  Also run proptest suites before libFuzzer
#   PROPTEST_CASES=2048 Case count for proptest when INCLUDE_PROPTEST=1
#   NO_CARGO_PROXY=1    Override git proxy config with empty CARGO_HTTP_PROXY

REMOTE="${UNIPN_FUZZ_REMOTE:-}"
if [ $# -ge 1 ] && printf '%s' "$1" | grep -q '@'; then
    REMOTE="$1"
    shift
fi

if [ -z "$REMOTE" ]; then
    echo "Usage: UNIPN_FUZZ_REMOTE=user@linux-host $0 [seconds] [jobs] [target...]" >&2
    echo "   or: $0 user@linux-host [seconds] [jobs] [target...]" >&2
    exit 2
fi

REMOTE_DIR="${UNIPN_FUZZ_DIR:-~/unipn-fuzz}"
SECONDS_ARG="${1:-30}"
if [ $# -ge 1 ]; then shift; fi
JOBS_ARG="${1:-8}"
if [ $# -ge 1 ]; then shift; fi

if [ $# -ge 1 ]; then
    TARGETS="$*"
else
    TARGETS="fuzz_xml fuzz_codecs fuzz_universal_engines fuzz_schema_generics"
fi

INCLUDE_PROPTEST="${INCLUDE_PROPTEST:-0}"
PROPTEST_CASES="${PROPTEST_CASES:-2048}"
NO_CARGO_PROXY="${NO_CARGO_PROXY:-0}"

case "$REMOTE" in
    *[!A-Za-z0-9._@-]*|'') echo "Invalid remote host: $REMOTE" >&2; exit 2 ;;
esac
case "$REMOTE_DIR" in
    *..*|*[!~/A-Za-z0-9._-]*|'') echo "Invalid remote dir: $REMOTE_DIR" >&2; exit 2 ;;
esac
case "$SECONDS_ARG" in
    *[!0-9]*|''|0) echo "Seconds must be a positive integer." >&2; exit 2 ;;
esac
case "$JOBS_ARG" in
    *[!0-9]*|''|0) echo "Jobs must be a positive integer." >&2; exit 2 ;;
esac
case "$PROPTEST_CASES" in
    *[!0-9]*|''|0) echo "PROPTEST_CASES must be a positive integer." >&2; exit 2 ;;
esac
for t in $TARGETS; do
    case "$t" in
        *[!a-z0-9_]*|'') echo "Invalid target name: $t" >&2; exit 2 ;;
    esac
done

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)
TMP_TAR=$(mktemp "${TMPDIR:-/tmp}/unipn-fuzz-XXXXXX.tar.gz")
trap 'rm -f "$TMP_TAR"' EXIT INT TERM

echo "[remote-fuzz] Packing UniPN sources from $REPO_ROOT ..."
tar -czf "$TMP_TAR" -C "$REPO_ROOT" Cargo.toml src tests examples fuzz/Cargo.toml fuzz/fuzz_targets

echo "[remote-fuzz] Preparing $REMOTE:$REMOTE_DIR ..."
RESOLVED_DIR=$(ssh -T -o BatchMode=yes "$REMOTE" sh <<EOF
set -eu
REMOTE_DIR='$REMOTE_DIR'
case "\$REMOTE_DIR" in
    '~/'*) REMOTE_DIR="\$HOME/\${REMOTE_DIR#'~/'}" ;;
    '~') REMOTE_DIR="\$HOME" ;;
esac
mkdir -p "\$REMOTE_DIR"
printf '%s\n' "\$REMOTE_DIR"
EOF
)

scp -q "$TMP_TAR" "$REMOTE:$RESOLVED_DIR/.sync.tar.gz"

echo "[remote-fuzz] Running on $REMOTE (dir=$RESOLVED_DIR, targets=$TARGETS, seconds=$SECONDS_ARG, jobs=$JOBS_ARG, proptest=$INCLUDE_PROPTEST) ..."
ssh -T -o BatchMode=yes "$REMOTE" sh <<EOF
set -eu
export PATH="\$HOME/.cargo/bin:\$PATH"
if [ '$NO_CARGO_PROXY' = '1' ]; then
    export CARGO_HTTP_PROXY=""
fi

cd '$RESOLVED_DIR'
rm -rf src tests examples fuzz/fuzz_targets
tar -xzf .sync.tar.gz
rm -f .sync.tar.gz

if ! command -v cargo-fuzz >/dev/null 2>&1; then
    echo "[remote-fuzz] Installing cargo-fuzz --locked ..."
    cargo install cargo-fuzz --locked
fi

if [ '$INCLUDE_PROPTEST' = '1' ]; then
    echo "[remote-fuzz] Running proptest suites with PROPTEST_CASES=$PROPTEST_CASES ..."
    PROPTEST_CASES=$PROPTEST_CASES cargo test --all-features --test prop_algorithms --test prop_codecs_and_degradation
fi

cd fuzz
echo "[remote-fuzz] Building fuzz targets ..."
cargo +nightly fuzz build

for target in $TARGETS; do
    echo "[remote-fuzz] Fuzzing \$target (seconds=$SECONDS_ARG, jobs=$JOBS_ARG) ..."
    rm -f fuzz-*.log
    mkdir -p "corpus/\$target"
    if [ '$JOBS_ARG' -le 1 ]; then
        cargo +nightly fuzz run "\$target" -- -max_total_time='$SECONDS_ARG'
    else
        cargo +nightly fuzz run "\$target" -- -max_total_time='$SECONDS_ARG' -jobs='$JOBS_ARG' -workers='$JOBS_ARG'
        echo "[remote-fuzz] Summary for \$target:"
        if ls fuzz-*.log >/dev/null 2>&1; then
            grep -E '^(Done [0-9]+ runs|#[0-9]+[[:space:]]+(DONE|INITED)|SUMMARY:)' fuzz-*.log | tail -n 20 || true
            total_runs=\$(awk '/^Done [0-9]+ runs/ { sum += \$2 } END { print sum + 0 }' fuzz-*.log)
            echo "[remote-fuzz] Total runs across $JOBS_ARG workers for \$target: \$total_runs"
        fi
        rm -f fuzz-*.log
    fi
    if [ -d "artifacts/\$target" ] && [ -n "\$(ls -A "artifacts/\$target" 2>/dev/null || true)" ]; then
        echo "[remote-fuzz] ERROR: crash/artifact files present under $RESOLVED_DIR/fuzz/artifacts/\$target:" >&2
        ls -la "artifacts/\$target" >&2
        exit 1
    fi
done

echo "[remote-fuzz] All requested targets completed cleanly."
EOF
