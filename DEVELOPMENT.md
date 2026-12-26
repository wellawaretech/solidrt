# Development

This document tells you how to work on SolidRT itself. To build an app with SolidRT, read the [README](README.md).

## Prerequisites

Install this software on all platforms:

- [Bun](https://bun.sh). It runs the CLI and the dev server.
- [Rust](https://rustup.rs), through rustup. The first build installs the pinned Rust version.
- `make`, CMake and a C/C++ toolchain. The build compiles SDL and other native libraries from source.
- `nasm`, on x64 only. libvpx uses it for its SIMD code.

The sections below give the details for each platform.

### Linux

The build also needs libclang and the development packages of SDL. CI installs the packages in [packages.txt](.github/actions/linux-system-deps/packages.txt).

On Ubuntu, run this command from the repo root to install them:

```sh
xargs -a .github/actions/linux-system-deps/packages.txt sudo apt-get install -y
```

On a different distribution, install the equivalent packages.

### macOS

Install the Xcode Command Line Tools and CMake. To build for iOS, install the full Xcode.

### Windows

The makefiles use a POSIX shell. Run `make` from Git Bash, not from PowerShell or cmd.

1. Install [Git for Windows](https://git-scm.com). It includes Git Bash.
2. Install the MSVC toolchain of Rust.
3. Install [Visual Studio Build Tools 2022](https://visualstudio.microsoft.com/downloads/) with the "Desktop development with C++" workload. This workload includes CMake.
4. Add the CMake folder to your `PATH`:
   `C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin`
5. Install LLVM. The QuickJS build uses its `libclang`. This PowerShell command does not need administrator rights:
   `winget install LLVM.LLVM --location "$env:LOCALAPPDATA\LLVM"`
6. Set the user environment variable `LIBCLANG_PATH` to `%LOCALAPPDATA%\LLVM\bin`.
7. Install [MSYS2](https://www.msys2.org).
8. In an MSYS2 shell, run `pacman -S make diffutils mingw-w64-x86_64-nasm`.
9. Add the `usr\bin` and `mingw64\bin` folders of MSYS2 to your `PATH`. Put them before the folders of Git.
10. Open a new terminal. The changes to the environment variables have no effect in an open terminal.

Use only the `make` of MSYS2:

- GnuWin32 Make 3.81 cannot read `C:/` paths. It stops with an error in `platform.mk`.
- The libvpx build runs `bash` scripts. A native Windows `make` can start the WSL launcher in System32 instead of the correct `bash`.

## Setup

Run these commands from the repo root:

```sh
git submodule update --init
bun install
```

The submodules contain the source of the vendored native libraries. They are in `forge/vendor` and `alloy/vendor`.

## Building

Run these commands from the repo root:

| Command             | Description                                         |
| ------------------- | --------------------------------------------------- |
| `make help`         | Show the build targets, with Android, iOS and dist  |
| `make client`       | Build the development client, `solidrt-go`          |
| `make runtime`      | Build the production runtime, `solidrt`             |
| `make flux`         | Build the `flux`, `fluxc` and `fluxrt` binaries     |
| `make format`       | Format the Rust code                                |

The build puts the binaries in `dist/<platform>/`.

A build is a release build by default. For a debug build, add `PROFILE=debug`.

On Windows and macOS, the first build also downloads the ANGLE libraries. The download is approximately 2 MB.

The runtime includes video playback by default. The capabilities, such as video, are Cargo features of `lattice`. To build a runtime without some of them, read [Build a custom runtime](docs/guides/custom-runtime.md).

## Testing

Run these commands from the repo root:

| Command             | Description                                                  |
| ------------------- | ------------------------------------------------------------ |
| `bun run sol check` | Bundle and typecheck the apps, the examples and the tests    |
| `bun run sol test`  | Run the JavaScript tests                                     |
| `make test`         | Run all Rust tests. This command takes many minutes          |

Before you run `bun run sol test`, run `make flux` and `make client`. The tests use these binaries.

## SOLIDRT_HOME

`SOLIDRT_HOME` tells the CLI to use the binaries of your checkout, not the published npm packages. Set it to the root of this repository:

```sh
export SOLIDRT_HOME=/path/to/solidrt
```

Set it in these conditions:

- You run an app that is not in this repository.
- You use your own Android or iOS builds.

It is not necessary for desktop builds when you run `sol` from this repository. The CLI then finds `dist/<platform>/` automatically.

## Contributing

For the contribution guidelines, read [CONTRIBUTING.md](CONTRIBUTING.md).
