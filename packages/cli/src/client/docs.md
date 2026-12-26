# sol client

{{ usage client }}

This command starts only the client part of [sol run](../server/docs.md). The
flags select the dev server:

| Flag | The client connects to |
| --- | --- |
| no flag | the dev server of the project (or file) in the current folder |
| `--port <N>` | the dev server on this port of this computer |
| `--server <host:port>` | the dev server at this address |

Use `--server` to connect a second computer to a server that you started with
`--lan`.

Without a flag and without a running server, the client starts on its own and
shows the player. With `--port` or `--server`, the server must run.

For a phone or a tablet, use [sol android](../android/docs.md).
