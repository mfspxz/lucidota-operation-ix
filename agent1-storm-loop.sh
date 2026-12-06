#!/bin/bash
export PATH="$HOME/.cargo/bin:$PATH"
cd ~/workspace/operation-ix/peer2peer-rs
LOG=~/workspace/operation-ix/agent1-build-loop.log
for i in $(seq 1 200); do
  out=$(cargo test -p p2p-crypto -p p2p-wire --offline 2>&1)
  echo "=== attempt $i $(date -u +%H:%M:%S) ===" >> "$LOG"
  echo "$out" >> "$LOG"
  if echo "$out" | grep -q 'test result:'; then
    echo "STORM_LOOP_SUCCESS attempt $i" >> "$LOG"
    exit 0
  fi
  if echo "$out" | grep -qE '^error\[|^error: could not compile'; then
    echo "STORM_LOOP_COMPILE_ERROR attempt $i" >> "$LOG"
    exit 2
  fi
  sleep 30
done
echo "STORM_LOOP_EXHAUSTED" >> "$LOG"
exit 1
