#!/bin/bash
# Window hunter: the VM exec fault latches per-file at creation time.
# Binaries born in a closed window are denied forever; cargo retries
# executing them forever. Strategy: probe with a fresh trivial binary
# until one runs (window open), then purge the born-denied build-script
# binaries so cargo relinks them inside the window, and run the build.
export PATH="$HOME/.cargo/bin:$PATH"
WS=~/workspace/operation-ix/peer2peer-rs
LOG=~/workspace/operation-ix/agent1-build-loop.log
PROBE_DIR=~/workspace/.scratch-exec-test/probes
mkdir -p "$PROBE_DIR"
echo 'fn main(){println!("probe-ok");}' > "$PROBE_DIR/probe.rs"

probe() {
  local n=$((RANDOM % 1000000))
  local bin="$PROBE_DIR/probe-$n"
  rustc "$PROBE_DIR/probe.rs" -o "$bin" 2>/dev/null || return 1
  local out
  out=$("$bin" 2>/dev/null) && [ "$out" = "probe-ok" ]
}

purge_denied() {
  # Build-script executables for every dep that has one, plus test
  # binaries of the two workspace crates: all must be reborn in-window.
  rm -f "$WS"/target/debug/build/*/build-script-build
  rm -f "$WS"/target/debug/deps/p2p_crypto-* "$WS"/target/debug/deps/p2p_wire-* \
        "$WS"/target/debug/deps/v3_vectors-* "$WS"/target/debug/deps/go_vectors-* 2>/dev/null
  find "$WS/target/debug/.fingerprint" -maxdepth 1 -type d \
    \( -name 'proc-macro2-*' -o -name 'quote-*' -o -name 'generic-array-*' \
       -o -name 'libc-*' -o -name 'curve25519-dalek-*' -o -name 'serde-*' \
       -o -name 'serde_core-*' \) -exec rm -rf {} + 2>/dev/null
  return 0
}

for round in $(seq 1 40); do
  # Wait for an open window.
  tries=0
  until probe; do
    tries=$((tries+1))
    if [ $tries -gt 240 ]; then
      echo "HUNTER_NO_WINDOW round $round $(date -u +%H:%M:%S)" >> "$LOG"
      exit 1
    fi
    sleep 15
  done
  echo "=== window open, round $round $(date -u +%H:%M:%S) ===" >> "$LOG"
  purge_denied
  out=$(cd "$WS" && cargo test -p p2p-crypto -p p2p-wire --offline 2>&1)
  echo "$out" >> "$LOG"
  if echo "$out" | grep -q 'test result:'; then
    echo "HUNTER_SUCCESS round $round" >> "$LOG"
    exit 0
  fi
  if echo "$out" | grep -qE '^error\[|^error: could not compile'; then
    echo "HUNTER_COMPILE_ERROR round $round" >> "$LOG"
    exit 2
  fi
  echo "--- round $round failed (window closed mid-build?), retrying ---" >> "$LOG"
  sleep 5
done
echo "HUNTER_EXHAUSTED" >> "$LOG"
exit 1
