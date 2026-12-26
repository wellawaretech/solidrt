# sol mcp

{{ usage mcp }}

This command gives a coding agent access to the running app over MCP. These
are the tools of the server:

| Subject | Tools | What the agent can do |
| --- | --- | --- |
| Clients | `list_clients` | list the connected clients, and read what the server serves |
| Logs | `get_logs` | read the output and the errors of the app, with the positions in your TSX files |
| Stats | `get_stats`, `set_stats_overlay` | read the performance figures, and show them on the screen |
| Render tree | `get_render_tree`, `get_snapshot` | read the live render tree, and make a screenshot of a node |
| GPU | `get_gpu_resources`, `get_texture`, `get_buffer`, `set_force_full_renders` | list the GPU resources, read textures and vertex buffers, and switch on full renders |
| Input | `send_input`, `set_window_size` | send input, and change the size of the window |
| Rest | `settle` | wait until the app is at rest |
| Time | `set_time_scale`, `step_frames` | change the speed of the app time or stop it, and run a number of frames |
| Code | `reload`, `load` | build the app again and send it to the clients, or change the entry |
| Input of the user | `mute_user_input`, `unmute_user_input` | ignore the input of the user while the agent measures or tests |
| Reload on save | `pause_watch`, `resume_watch` | stop the reload on save while the agent edits |
| Links | `send_link`, `get_location`, `get_requested_links` | open the screen that a link names, read where the app is, and read the links that the app asked to open |
| Shares | `get_requested_shares` | read what the app gave to the share sheet |
| Haptics | `get_requested_haptics` | read the touch feedback that the app asked for |
| Clipboard | `get_clipboard` | read what the app copied last, a text or a PNG image |
| File dialogs | `get_dialog`, `answer_dialog` | read the request of a file dialog, and answer it |
| Background | `send_wake` | send a wake to the app |
| Platform | `get_availability` | read what the platform of the app has, for example a file dialog, a link opener or the share sheet |
| Permissions | `get_permission` | read what the user allows, for example the camera and the microphone |
| Runtime policies | `get_policies` | read the runtime policies that apply |
| Assets | `get_assets` | read what each file in `assets/` ships as |
| Debug commands | `list_debug`, `call_debug` | list and call the debug commands that the app itself registers |

## Options

{{ options mcp }}

| Option | Description |
| --- | --- |
| `--port <N>` | Connects to the dev server on this port. The default is the dev server of the project in the current folder. |

## Connect an agent

A new project contains an `.mcp.json`. Thus, Claude Code attaches to your
running app with no setup.

Other agents keep their list of servers in their own file. Add this command to
that file, and run it from the project root:
`bun node_modules/@solidrt/cli/bin/sol mcp`. `agents/debugging.md` in this
package gives the file for each agent.

## Why the app is open to inspection

An agent that works on your app must be able to see what the app does, and not
only its source. For this reason, you can inspect a SolidRT app from outside.

Each tool is a thin layer on the HTTP control API of the dev server. Thus, a
shell script or a CI step can do the same without MCP. Refer to
`agents/debugging.md`.
