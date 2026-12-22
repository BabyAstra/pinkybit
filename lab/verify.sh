#!/bin/bash
# Run only in the disposable, network-disabled test container.
set -euo pipefail
case_id=$(cat /proposal/test-name)
[[ "$case_id" =~ ^baby_astra_[0-9a-f]{16}$ ]]
export HOME=/tmp CARGO_HOME=/tmp/cargo
mkdir "$CARGO_HOME"
cp /vendor-config "$CARGO_HOME/config.toml"
for version in before after; do
    dest=/tmp/$version
    mkdir -p "$dest/tests" "$dest/compiler"
    cp -R /base/{Cargo.toml,Cargo.lock,stdlib,examples,runtime} "$dest/"
    for file in /base/{compiler,tests}/*.rs; do
        relative=${file#/base/}
        if [[ "$relative" == tests/check.rs || ("$version" == after && "$relative" == compiler/check.rs) ]]; then
            file=/proposal/$relative
        fi
        cp "$file" "$dest/$relative"
    done
done
cd /tmp/before
if cargo test --frozen --test check "$case_id" -- --exact > /tmp/red 2>&1; then
    exit 1
fi
grep -Fq "test $case_id ... FAILED" /tmp/red
cd /tmp/after
cargo test --frozen
