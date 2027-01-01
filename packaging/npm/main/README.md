# mi-agent

[mi](https://github.com/miyu-agent/mi) is an extremely lightweight agent harness for the terminal. Up to version 2026.12.3 it was called LiteMiyu.

```bash
npm install -g mi-agent
mi
```

The former command `litemiyu` is installed as well and does the same. If the old `litemiyu` package is still installed, replace it first:

```bash
npm install -g --force mi-agent
npm uninstall -g litemiyu
npm install -g mi-agent
```

Removing the old package also removes the new `litemiyu` command, and the last line brings it back.

This package does not contain the programs themselves. It depends on one small package per platform, and npm installs only the one that matches your machine:

| Platform | Package |
|---|---|
| Linux x86_64 | `@miyu-agent/mi-agent-linux-x64` |
| Linux aarch64 | `@miyu-agent/mi-agent-linux-arm64` |
| macOS on Apple silicon | `@miyu-agent/mi-agent-darwin-arm64` |

The programs are the same files as in the archive on the [GitHub Release](https://github.com/miyu-agent/mi/releases) of the same version. Windows and Intel Macs are not supported.

After installation, a script replaces the commands with hard links to the programs, so that running them does not start Node.js. If your package manager does not run installation scripts, each command stays a short Node.js script that starts the program for you. Nothing else changes.

Other ways to install mi, and the documentation, are in the [repository](https://github.com/miyu-agent/mi).

## License

AGPL-3.0-or-later. The core library is licensed under MPL-2.0. Both texts and the licenses of the bundled third-party code are inside the platform package.
