# Contributing

Thanks for improving LeanCode.

## Proposing changes

- Open an issue before larger work.
- Keep one concern per pull request.
- Compression changes must stay deterministic and recoverable: the original
  bytes are always retrievable.

## Development setup

```bash
cargo build --release --offline
cargo test --offline
./tests/smoke.sh
```

## Coding style

- Idiomatic Rust, no new dependencies without a stated reason.
- Every trimming rule needs a test proving the exact original is recoverable.
- Mode detection changes need quoted/fenced-example tests.
- Never print secrets; logs redact secret-looking values.

## Commit conventions

Short imperative subject, then a body explaining why:

```text
mode: ignore keywords inside fenced code blocks

A pasted snippet containing "stop leancode" switched the session mode.
```

## Pull requests

- Describe the motivation and the behavior change.
- Paste `cargo test` and `./tests/smoke.sh` output.

## Issues

Use the issue templates for bug reports and feature requests.
