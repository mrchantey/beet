cd /runners/r10/repos/beet/.agents/tmp/outliner-bench
export CARGO_TARGET_DIR=/runners/r10/repos/beet/.agents/tmp/outliner-bench/target-syn
time cargo build --release -p "path+file:///runners/r10/repos/beet/.agents/tmp/outliner-bench/syn"
cargo build --release -p "path+file:///runners/r10/repos/beet/.agents/tmp/outliner-bench/syn" --target wasm32-unknown-unknown; echo "wasm rc $?"
ls -l target-syn/release/bench_syn
target-syn/release/bench_syn /runners/r10/repos/beet/crates
target-ra_syntax/release/bench_ra_syntax /runners/r10/repos/beet/crates
target-tree_sitter/release/bench_tree_sitter /runners/r10/repos/beet/crates
