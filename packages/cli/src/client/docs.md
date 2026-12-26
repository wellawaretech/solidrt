# sol client

{{ usage client }}

This command starts only the client part of [sol run](../server/docs.md). The
client connects to the dev server of the project (or file) in the current
folder. `--port` and `--server` select a different server.

Use `--server` to connect a second computer to a server that you started with
`--lan`.

Without a flag and without a running server, the client starts on its own and
shows the player. With `--port` or `--server`, the server must run.

For a phone or a tablet, use [sol android](../android/docs.md).

## Options

{{ options client }}

| Option | Description |
| --- | --- |
| `--port <N>` | Connects to the dev server on this port of this computer. |
| `--server <host:port>` | Connects to the dev server at this address. |
| `--size <WxH>` | The size of the window in logical points. The default is the `windowSize` of the project, or 1280x720. |
| `-c, --client <N>` | The client number. Each number has its own data. The default is 0. |
| `--data-root <dir>` | The folder with the data of the local clients. The default is `~/.solidrt/clients`. |
