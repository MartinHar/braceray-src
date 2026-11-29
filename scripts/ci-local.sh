#!/usr/bin/env bash
# Runs the CI checks on this Mac, so a push doesn't have to find the failures.
#
#   scripts/ci-local.sh                 # mac + linux (the default before a push)
#   scripts/ci-local.sh mac             # only some stages
#   scripts/ci-local.sh stress          # only after changing UI tests
#
# Run it only when it's really needed (before a push of risky or platform-specific
# changes), not after every edit: the normal quality gates cover day-to-day work.
#
# Stages:
#   mac     fmt, clippy, alloc-stats clippy + test, tests, cargo deny, release build (macOS)
#   linux   the same CI job in Docker (Debian, native arm64; CI runs x86_64)
#   stress  the app's UI tests STRESS_RUNS times (default 3) while half the cores are
#           busy, to shake out the timing races a slow CI runner hits. Not in the default.
#   bench   cargo bench -p braceray-core -- --quick (compare with docs/PERF.md)
#
# Easy on the Mac: everything runs at low priority (nice) on at most half the cores
# (cargo jobs, Docker CPUs and the stress load), so the machine stays cool and usable.
#
# Windows isn't covered yet: its build needs Microsoft's Windows SDK (planned for the
# Windows test phase, a UTM VM). CI's Windows job remains the only Windows check.
#
# A separate target dir (target/ci) keeps CI's RUSTFLAGS from rebuilding the normal one.

set -euo pipefail
cd "$(dirname "$0")/.."

export CARGO_TERM_COLOR=always RUSTFLAGS="-D warnings" CARGO_TARGET_DIR=target/ci
STRESS_RUNS=${STRESS_RUNS:-3}
CORES=$(sysctl -n hw.ncpu 2>/dev/null || nproc)
HALF=$(( CORES / 2 > 0 ? CORES / 2 : 1 ))
export CARGO_BUILD_JOBS=$HALF
renice -n 10 $$ >/dev/null 2>&1 || true # children (cargo, rustc, tests) inherit it
IMAGE=braceray-ci-linux
stages=("$@")
[ ${#stages[@]} -eq 0 ] && stages=(mac linux)

results=()
step() { printf '\n\033[1;34m==> %s\033[0m\n' "$*"; }
pass() { results+=("✅ $1"); }

# The checks of CI's build job, in order (.github/workflows/ci.yml). $1 runs a command.
checks() {
  local run=$1
  $run cargo fmt --all -- --check
  $run cargo clippy --workspace --all-targets -- -D warnings
  $run cargo clippy -p braceray-app --all-targets --features alloc-stats -- -D warnings
  $run cargo test -p braceray-app --features alloc-stats --lib alloc_stats
  $run cargo test --workspace --no-fail-fast
  $run cargo build --release -p braceray-app
}
here() { step "$*"; "$@"; }
# No debug info in Docker: Docker Desktop's ~8 GB VM ran out of memory linking the test
# binaries in parallel (ld killed by signal 9); without it linking needs far less.
in_docker() {
  step "[linux] $*"
  docker run --rm -t --cpus "$HALF" \
    -v "$PWD":/src \
    -v braceray-ci-target:/target -v braceray-ci-registry:/usr/local/cargo/registry \
    -e CARGO_TARGET_DIR=/target -e RUSTFLAGS -e CARGO_TERM_COLOR -e CARGO_BUILD_JOBS \
    -e CARGO_PROFILE_DEV_DEBUG=0 -e CARGO_PROFILE_TEST_DEBUG=0 \
    "$IMAGE" "$@"
}

stage_mac() {
  checks here
  here cargo deny check
  pass "mac: fmt, clippy, tests, deny, release build"
}

stage_linux() {
  docker info >/dev/null 2>&1 || { open -a Docker; step "waiting for Docker"; until docker info >/dev/null 2>&1; do sleep 2; done; }
  step "[linux] image"
  docker build -q -t "$IMAGE" -f scripts/ci-linux.Dockerfile scripts >/dev/null
  checks in_docker
  pass "linux: fmt, clippy, tests, release build"
}

stage_stress() {
  step "stress: building the UI tests"
  cargo test -p braceray-app --tests --no-run
  local pids=()
  for _ in $(seq "$HALF"); do yes >/dev/null & pids+=($!); done
  trap 'kill "${pids[@]}" 2>/dev/null || true' EXIT
  local i
  for i in $(seq "$STRESS_RUNS"); do
    step "stress: run $i/$STRESS_RUNS ($HALF of $CORES cores busy)"
    if ! cargo test -p braceray-app --tests -q 2>&1 | tail -40; then
      kill "${pids[@]}" 2>/dev/null || true
      echo "❌ stress run $i failed"
      exit 1
    fi
  done
  kill "${pids[@]}" 2>/dev/null || true
  trap - EXIT
  pass "stress: UI tests x$STRESS_RUNS under load"
}

stage_bench() {
  here cargo bench -p braceray-core -- --quick
  pass "bench: done (compare with docs/PERF.md)"
}

for s in "${stages[@]}"; do
  case $s in
    mac | linux | stress | bench) "stage_$s" ;;
    *) echo "unknown stage: $s (mac, linux, stress, bench)"; exit 2 ;;
  esac
done

printf '\n\033[1;32mAll local checks passed:\033[0m\n'
printf '  %s\n' "${results[@]}"
echo "  (Windows: not checked locally yet)"
