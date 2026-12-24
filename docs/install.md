# Install PotatoLang

The release installer supports 64-bit Linux and macOS. It installs under your home directory and does not need `sudo` or Rust.

## Install

Run this in a shell:

```sh
curl -fsSL https://raw.githubusercontent.com/devnull37/PotatoLang/main/scripts/install.sh | sh
```

The installer detects the operating system and CPU, downloads the matching archive for the latest release, verifies it against `SHA256SUMS`, and installs the `potato` command. It places the executable and its AOT runtime libraries in `~/.local/opt/potatolang/`; `~/.local/bin/potato` points to the installed version. If `~/.local/bin` is not on `PATH`, the installer prints the line to add to your shell profile.

To install a specific release, set its tag:

```sh
curl -fsSL https://raw.githubusercontent.com/devnull37/PotatoLang/main/scripts/install.sh \
  | PTL_VERSION=v2.0.0 sh
```

The installer selects these assets:

| System | Release target |
|---|---|
| Linux x86-64 with glibc 2.35 or newer | `x86_64-unknown-linux-gnu` |
| Linux x86-64 with musl or an older glibc | `x86_64-unknown-linux-musl` (a static program, without the C sandbox library) |
| Linux ARM64 with glibc 2.35 or newer | `aarch64-unknown-linux-gnu` |
| macOS Intel | `x86_64-apple-darwin` |
| macOS Apple silicon | `aarch64-apple-darwin` |

Windows releases are supplied as ZIP files for manual installation. Extract the archive and add the extracted directory to `PATH`; the shell installer does not run on Windows.

## Verify

```sh
potato --version
potato spec
```

You can also verify a downloaded archive yourself. Download its matching `SHA256SUMS` file into the same directory, then run:

```sh
archive=potato-v2.0.0-x86_64-unknown-linux-gnu.tar.gz
grep -F "  $archive" SHA256SUMS | sha256sum -c -      # Linux
grep -F "  $archive" SHA256SUMS | shasum -a 256 -c - # macOS
```

## Upgrade

Run the install command again. It switches `~/.local/bin/potato` to the selected version. Older version directories remain available under `~/.local/opt/potatolang/` so you can switch back or remove them yourself.

## Uninstall

```sh
rm -f ~/.local/bin/potato
rm -rf ~/.local/opt/potatolang
```

Remove the `~/.local/bin` PATH line from your shell profile if nothing else there needs it.

## Offline installation

On a connected machine, download the archive for your OS/CPU and the release's `SHA256SUMS` file. Transfer both files to the offline machine and verify the selected archive against its line in `SHA256SUMS`. Extract it, then copy the archive directory's contents into `~/.local/opt/potatolang/<version>/<target>/`, preserving the `deps/` directory and file timestamps. For example:

```sh
grep -F '  potato-v2.0.0-x86_64-unknown-linux-gnu.tar.gz' SHA256SUMS | sha256sum -c -
tar -xzf potato-v2.0.0-x86_64-unknown-linux-gnu.tar.gz
mkdir -p ~/.local/opt/potatolang/2.0.0/x86_64-unknown-linux-gnu
cp -Rp potato-v2.0.0-x86_64-unknown-linux-gnu/. ~/.local/opt/potatolang/2.0.0/x86_64-unknown-linux-gnu/
mkdir -p ~/.local/bin
ln -s "$HOME/.local/opt/potatolang/2.0.0/x86_64-unknown-linux-gnu/potato" ~/.local/bin/potato
```

Replace the version and target with those in the archive name. Add `~/.local/bin` to `PATH` if needed. Do not copy only the executable: the archive also carries the static runtime libraries used by `potato bake --to exe`.

## Build from source

Install a current stable Rust toolchain with [rustup](https://rustup.rs), then build the executable and static runtime:

```sh
git clone https://github.com/devnull37/PotatoLang.git
cd PotatoLang
cargo build --locked --release --manifest-path potato_lang/Cargo.toml --bin potato --lib
./potato_lang/target/release/potato --version
```

The build outputs stay together under `potato_lang/target/release/`. Run the binary there so it can find `libpotatolang.a` and the `ptl_rt` archive in `deps/`. `cargo install --path potato_lang --locked` installs the CLI alone; it does not install these sidecar libraries for native baking.

## Native executable baking

The release archives include `libpotatolang.a` beside `potato` and the matching `libptl_rt` static archive(s) in `deps/`. On Linux, `potato bake program.ptl --to exe` also needs GCC (`gcc`) at bake time. It compiles the generated C file and links these shipped archives; the resulting executable does not need the PotatoLang compiler. The current bake linker uses GNU/Linux flags, so use it on Linux. `PTL_AOT_RUNTIME=/path/to/libpotatolang.a` selects a different compiler runtime archive; place its matching `libptl_rt` archive beside it or in a `deps/` child directory.
