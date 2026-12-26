# sol demo

{{ usage demo }}

This command runs a demo of a SolidRT package, or lists the demos.

The SolidRT packages have demos. The CLI ships all of them as finished
bundles. Thus, every installation has all the demos, also when the packages
are not installed. Without an argument, the command prints a list with
numbers:

```
  1  3d/the-third-dimension
  2  components/gallery
```

`sol demo 1` runs the first demo. It starts a dev server and a local client
window, as [sol run](../server/docs.md) does for a project. The options of the
server are the same, for example `--lan` to connect a device. The
[console](../console/docs.md) shows a demo that runs as it shows any other
app, with its tree, its stats and its control API.

You can also use the full name, for example `sol demo 3d/the-third-dimension`.
Use the full name in a script, because the numbers change when the list
changes.

## How a package ships its demos

In the repository, a package keeps its demos in its `demos/` folder. This
folder is one project. It has its own package.json, one `assets/` folder, and
one `src/<name>.tsx` for each demo.

The CLI ships this project as bundles in `dist/demos/<package>/`. The command
`make -C packages/cli demos` builds them. It also converts the assets, with
`sol assets --output`. `sol demo` serves the project with the selected bundle
as its entry. It uses `--raw-assets`, so you do not have to install a tool.

The demos of one package share one dev server and one port. If you start a
second demo of the same package while the first one runs, the command tells you
so. Demos of different packages can run at the same time.

## Edit a demo

`sol demo` runs the bundles. An edit of the source of a demo does not reload
it. To work on a demo in a checkout of the repository:

1. Go to the `demos/` folder of the package.
2. Run `sol run src/<name>.tsx --project`.
3. When you are done, build the bundles again with
   `make -C packages/cli demos`.
