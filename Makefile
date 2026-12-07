.PHONY: db check test deploy
db:
	bash scripts/dev-db.sh
check:
	cargo fmt --all --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo t --workspace
	node --test crates/xtrackr/assets/x.test.mjs
test:
	cargo t --workspace
deploy:
	bash scripts/deploy.sh
