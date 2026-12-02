#!/bin/bash
# Build release, run an IPA for up to $2 seconds (default 40), print the tail after CPU start.
cd /d/Projects/touchHLE-ios6
export PATH="$HOME/.cargo/bin:/c/Program Files/CMake/bin:$PATH" CMAKE_POLICY_VERSION_MINIMUM=3.5
cargo build --release 2>&1 | grep -E "^error" -A8 | head -40
[ "${PIPESTATUS[0]}" != 0 ] && { echo BUILD FAILED; exit 1; }
timeout "${2:-40}" ./target/release/touchHLE.exe "${1:-test_ipas/CarEscape1.ipa}" > run.log 2>&1
echo "exit $?"
grep -v "unhandled" run.log | sed -n '/CPU emulation begins/,$p' | grep -vE "^\s*$" | tail -${3:-20}
