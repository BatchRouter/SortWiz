# Contributing

Thank you for helping.

1. Fork the repository and branch from `dev`.
2. Make one change per pull request.
3. Run the checks.
4. Open the pull request against `dev`.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

`cargo test -- --ignored` also asks the real online services. It needs a connection.

You can watch the window change while you write with [live mode](https://github.com/BatchRouter/CoreWiz/blob/dev/AI/instructions/live.md).

If a file is sorted wrong, a file name or a small file without private content helps a lot. Say in the pull request what you tried and on which system. By contributing you agree that your work is licensed under Apache-2.0.

Everyone here follows the [code of conduct](CODE_OF_CONDUCT.md).
