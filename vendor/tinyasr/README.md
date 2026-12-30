Vendored from https://github.com/dkaraush/tinyasr at c2e03f26442ab2e4b9e14c3919a85eede2f86d84.
Cargo.toml, LICENSE and src are the upstream Rust runtime. Model weights are downloaded separately.
The Rust sources are formatted with rustfmt. OpenDictate adds Session::at_endpoint in src/session.rs to distinguish a finalized turn from a mid-sentence commit.
