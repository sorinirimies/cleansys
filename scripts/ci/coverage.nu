#!/usr/bin/env nu
# ──────────────────────────────────────────────────────────────────────────────
# CleanSys — line coverage gate (cargo-llvm-cov)
# ──────────────────────────────────────────────────────────────────────────────
# Fails when line coverage of the workspace is below THRESHOLD. Run in an isolated target
# dir: old test binaries in target/ are picked up by llvm-cov even after its own clean, which
# inflates the missed lines. The threshold only goes up: raise it when coverage rises.
#
# Usage: nu scripts/ci/coverage.nu
# ──────────────────────────────────────────────────────────────────────────────

# Minimum line coverage, in percent, of the whole workspace.
export const THRESHOLD = 90

export def coverage_args [] {
    [llvm-cov --workspace --all-features --fail-under-lines $THRESHOLD]
}

# The caller supplies the temporary root and operation so cleanup and failure
# propagation can be tested without building the workspace.
export def run_with_target [root: string, operation: closure]: nothing -> int {
    let target = (mktemp -d --tmpdir-path $root "cleansys-coverage-XXXXXXXX")
    let status = try {
        with-env {CARGO_TARGET_DIR: $target} { do $operation }
    } catch {|error|
        rm -rf $target
        error make $error
    }
    rm -rf $target
    $status
}

def main [] {
    let root = (mktemp -d)
    let status = try {
        run_with_target $root {
            let result = (^cargo ...(coverage_args) | complete)
            print --no-newline $result.stdout
            print --no-newline --stderr $result.stderr
            $result.exit_code
        }
    } catch {|error|
        rm -rf $root
        error make $error
    }
    rm -rf $root
    if $status != 0 { exit $status }
}
