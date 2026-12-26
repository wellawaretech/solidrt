# Build with an AI agent

A coding agent can write a SolidRT app with you. It can also see and use the
app while the app runs. It reads the elements on the screen, taps a button,
reads the logs and takes a picture. Thus, it can examine its own work.

The connection uses MCP, a standard protocol between agents and tools. A
project from `bun create solidrt` is ready for it.

## 1. Start the app

```sh
bun run dev
```

Keep it open. The agent uses the app that you see. It does not start a
second one.

## 2. Start the agent

Start the agent in the root folder of the project.

- **Claude Code** reads `.mcp.json` from the project. The first time, it
  asks you to approve the `solidrt` server. Approve it. To see the
  connection, type `/mcp`.
- **Other agents** read a file of their own. Add the server there:

| Agent | File | Key |
| --- | --- | --- |
| Cursor | `.cursor/mcp.json` | `mcpServers` |
| VS Code | `.vscode/mcp.json` | `servers` |
| Gemini CLI | `.gemini/settings.json` | `mcpServers` |
| Codex CLI | `~/.codex/config.toml` | `[mcp_servers.solidrt]` |

For example, this is the complete `.cursor/mcp.json`:

```json
{
  "mcpServers": {
    "solidrt": {
      "command": "bun",
      "args": ["node_modules/@solidrt/cli/bin/sol", "mcp"]
    }
  }
}
```

For the other agents, use the same name, command and arguments, in the format
of the file. We tested only Claude Code. If the connection does not work, see
the documentation of your agent.

## 3. Give it a task

Tell the agent what the user must see, and tell it to examine the result:

> Add a button to the screen of a book that opens the book in the browser.
> Then use the running app: open a book, take a picture, and make sure that
> the button is on the screen.

When the agent changes the app, the app loads again. You see each change in
the window.

## What the agent reads

The project has a file `AGENTS.md`. It tells the agent how SolidRT is
different from a web framework. It also names the file to read before each
type of work. Each SolidRT package also has an `AGENTS.md`, for the version
that you installed.

Write the rules of your own project in `AGENTS.md` too. If your agent reads
a different file, refer to `AGENTS.md` from there.

## What the agent can do

| Work | Tools |
| --- | --- |
| Read the screen | `get_render_tree`, `get_snapshot` |
| Read the logs, with the lines of your source | `get_logs` |
| Tap, type and scroll | `send_input` |
| Wait until the app has no more work | `settle` |
| Open a screen | `send_link`, `get_location` |
| Stop the time and move it frame by frame | `set_time_scale`, `step_frames` |
| Load the app again | `reload` |
| Call a command of your app | `call_debug` |

The tools use only the dev server on your computer. A packed app does not
have this connection.

More than one client can be connected, for example a window and a phone. The
agent can see all of them. Tell it which one to use.

## Give the agent a shortcut

Some states are slow to reach, for example a list with 100 books. Register a
command that makes the state. For the app from
[Build a small app](/guides/first-app/), put this in `src/debug.ts`, and add
`import "./debug"` to `src/index.tsx`:

```tsx file=src/debug.ts with=examples/reading-list
import { registerDebug } from "sol:dev"
import { addBook } from "./books"

registerDebug("fill", async (args: { count: number }) => {
  for (let i = 1; i <= args.count; i++) {
    await addBook({ key: `demo-${i}`, title: `Book ${i}`, author: "Demo" })
  }
})
```

Then the agent calls `fill` and examines the result. A test can call it too,
with `app.debug("fill", { count: 100 })`.

## Get good results

- Give one task at a time. Examine the result, then commit it.
- Tell the agent to write a test for each function that it adds.
  [Test your app](/guides/testing/) shows how.
- Do not use the app while the agent uses it. The agent can block your
  input for a short time. If the window does not respond, look at what the
  agent does.
- The agent asks for approval for each tool. In Claude Code, you can approve
  all tools of this server: add `mcp__solidrt` to `permissions.allow` in
  your settings.

## Next steps

- [Dev loop](/guides/dev-loop/): what causes a reload, and more devices.
- [Test your app](/guides/testing/): make sure that a change does not
  break the app.
