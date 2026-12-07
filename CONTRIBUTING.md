# Contributing to feathermail

Thanks for helping. Bug reports, ideas, docs fixes and pull requests are all welcome.

## Before you start

- **Bugs**: open an issue with the steps to reproduce, what you expected and what happened. The output of `feathermail --version` and, if relevant, the raw message (`feathermail show ID --raw`, with private data removed) help a lot.
- **Features**: open an issue first and describe the problem you want to solve. feathermail stays small on purpose, so a short discussion saves you from building something that will not be merged.
- **Security issues**: do not open a public issue. See [SECURITY.md](SECURITY.md).

## Development setup

You need a current stable Rust toolchain ([rustup](https://rustup.rs)).

```sh
git clone https://github.com/cloogmbh/feathermail
cd feathermail
cargo run -- serve
```

The web UI lives in `web/` as plain HTML, CSS and JavaScript and is compiled into the binary, so rebuild to see changes.

## The gate

Every pull request must pass the same check that CI runs, with zero warnings:

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

The end-to-end tests in `tests/e2e.rs` start the real binary on free ports and talk SMTP and HTTP over sockets, so they need no setup.

## Guidelines

- **Light is the product.** Every dependency and every byte of memory needs a reason. Prefer about a hundred lines of own code over a new crate, and mention binary size changes in the pull request (`cargo build --release`, then check the size of `target/release/feathermail`).
- **Stable contracts.** The JSON shapes of the API, CLI `--json` output and exit codes are used by scripts and agents. Changing them is a breaking change.
- **Secure by default.** The binary binds to localhost, mail content is untrusted and stays sandboxed, and requests from foreign origins cannot change state.
- **Tests** cover behaviour, not lines. Add an end-to-end test for new protocol or API behaviour and unit tests for pure logic.
- **Docs** change with the code: README, `docs/`, `AGENTS.md` (printed by `--help-agents`) and the agent skill in `skills/`.
- **English** for code, docs, UI and commit messages. The name is always written `feathermail`.

## Commits and pull requests

- Use [Conventional Commits](https://www.conventionalcommits.org): `feat: ...`, `fix: ...`, `docs: ...`. The body explains why the change is needed.
- Keep pull requests focused on one change and add an entry to `CHANGELOG.md` under a new `Unreleased` heading when users will notice it.

## Releases

Maintainers release by bumping the version in `Cargo.toml`, moving the changelog entries under the new version and pushing a `vX.Y.Z` tag. CI then publishes the binaries, the Docker image and the Homebrew formula.

## Code of conduct

This project follows the [Contributor Covenant](CODE_OF_CONDUCT.md). By taking part, you agree to uphold it.
