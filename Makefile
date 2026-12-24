.PHONY: db check test release
db:
	bash scripts/dev-db.sh
check:
	cargo fmt --all --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo t --workspace
	node --test crates/xtrackr/assets/x.test.mjs
test:
	cargo t --workspace
release:
	bash scripts/build-release.sh
