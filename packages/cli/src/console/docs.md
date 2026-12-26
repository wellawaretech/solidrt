# sol console

{{ usage console }}

The dev console shows the dev servers that run on this computer, and the
clients that are connected to each one. It has a button that starts a local
client for a server.

No dev server serves the console. The CLI ships the console as a compiled
file, `dist/console.solapp` (refer to [sol pack --app](../pack/docs.md)). This
command starts the `solidrt` runner on that file. Thus, the console opens
immediately, and it runs the same with or without an open project.

In a checkout of the repository, build the file with
`make -C packages/cli dist/console.solapp`. Build it again after you edit
`apps/console`.

## Options

{{ options console }}

| Option | Description |
| --- | --- |
| `-- <args...>` | Everything after `--` goes to the console as its arguments. |
