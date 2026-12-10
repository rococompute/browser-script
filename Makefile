.PHONY: build guest test

build:
	cargo build --locked --release

guest:
	CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
	CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUSTFLAGS='-C linker-flavor=ld.lld -C relocation-model=static -C link-arg=--image-base=0x400000' \
	cargo build --locked --release --target aarch64-unknown-linux-musl

test: build
	python3 tests/chromium.py
