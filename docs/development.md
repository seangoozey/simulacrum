# Development setup

## Required

1. Git for Windows.
2. Rust installed through rustup, using the stable x86_64-pc-windows-msvc
   toolchain. Include rustfmt and Clippy.
3. Visual Studio Build Tools with the Desktop development with C++ workload,
   x64/x86 MSVC tools, and a Windows SDK. The full Visual Studio IDE is optional.

Official setup: https://learn.microsoft.com/en-us/windows/dev-environment/rust/setup

Once installed, verify with:

```powershell
git --version
rustup show
rustc --version
cargo --version
rustup component add rustfmt clippy
```

## Recommended

- VS Code with rust-analyzer, or another Rust-capable editor.
- GitHub CLI for pull requests and CI inspection; Git alone can push commits.
- A Windows VM with disposable virtual disks for restore and clone testing.
- Dedicated disposable physical disks and a USB/SATA adapter for hot-swap tests.
- WinDbg and Sysinternals Process Monitor when native I/O debugging is needed.

Start tests with file-backed disk fixtures. Physical-disk write tests must use
explicitly selected disposable targets. Never infer write authorization from a
disk number alone; validate device identity immediately before writing.

## Repository workflow

Remote: https://github.com/seangoozey/simulacrum

Keep completed development work committed and pushed to origin. Do not force-push
or overwrite remote changes. Fetch before integrating remote work and report
authentication or push failures explicitly. Do not commit secrets, generated
build output, or large disk images. Store small deterministic archive fixtures
under version control when format implementation begins.

Once a Cargo workspace exists, routine checks should include cargo fmt --check,
cargo clippy, and cargo test, with Windows CI and archive compatibility checks.
