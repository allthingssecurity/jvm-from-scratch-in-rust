#!/bin/sh
# Runs inside the lab VM (Ubuntu 24.04, x86-64): swap for the Rust compiler on
# a 1 GB machine, Ubuntu's own Rust toolchain, OpenJDK 21 (the reference JVM
# and the class library cortado boots), and the tools the book uses to watch
# a JVM: perf, gdb, strace, and a C compiler for JNI tests.
set -e
RUST=${RUST:-1.97}     # rustc-1.97 and cargo-1.97 are in noble-updates
if ! swapon --show | grep -q /swapfile; then
  sudo fallocate -l 2G /swapfile && sudo chmod 600 /swapfile
  sudo mkswap /swapfile >/dev/null && sudo swapon /swapfile
  echo '/swapfile none swap sw 0 0' | sudo tee -a /etc/fstab >/dev/null
fi
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1
sudo apt-get update -qq
sudo -E apt-get install -y -qq \
  build-essential pkg-config git "rustc-$RUST" "cargo-$RUST" \
  "rustfmt-$RUST" "rust-$RUST-clippy" \
  openjdk-21-jdk-headless gdb strace ltrace binutils jq python3 \
  hyperfine time \
  linux-tools-common "linux-tools-$(uname -r)" >/dev/null
# Ubuntu installs the versioned toolchain under /usr/lib/rust-$RUST/bin;
# plain `cargo`, `rustc`, `rustfmt` and `cargo clippy` point there.
for b in /usr/lib/rust-"$RUST"/bin/*; do
  sudo ln -sf "$b" /usr/local/bin/"$(basename "$b")"
done
echo "kernel $(uname -r)"
rustc --version; cargo --version; rustfmt --version; cargo clippy --version
java -version 2>&1; javac -version 2>&1
perf --version; gdb --version | head -1
