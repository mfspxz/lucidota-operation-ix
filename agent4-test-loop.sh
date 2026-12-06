#!/bin/bash
export PATH="$HOME/.cargo/bin:$PATH"
cd ~/workspace/operation-ix/ix-rs
export CARGO_TARGET_DIR=$HOME/workspace/organelles/target
LOG=~/workspace/operation-ix/agent4-test-loop.log
: > "$LOG"
for i in $(seq 1 20); do
  echo "=== attempt $i $(date -u +%H:%M:%S)" >> "$LOG"
  out=$(CARGO_BUILD_JOBS=1 cargo test -p ix-query -p ixrs -- --nocapture 2>&1)
  echo "$out" > ~/workspace/operation-ix/agent4-test-last.txt
  if echo "$out" | grep -q "test result"; then
    echo "TESTS-RAN attempt $i" >> "$LOG"
    echo "$out" | grep -E "test result|running" >> "$LOG"
    exit 0
  fi
  echo "blocked: $(echo "$out" | grep -oE 'failed to map segment|signal: 11' | head -1)" >> "$LOG"
  sleep 60
done
echo "EXHAUSTED" >> "$LOG"
