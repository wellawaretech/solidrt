# create-solidrt

Scaffold a new [SolidRT](https://github.com/wellawaretech/solidrt) project:

```sh
bun create solidrt my-app
cd my-app
bun run dev
```

This forwards to `sol init` from `@solidrt/cli`, which writes a starter project
(package.json, tsconfig.json, AGENTS.md, src/index.tsx) into a new folder and
installs the dependencies. The folder must not exist.

A picker asks which extensions the app uses. To select them without the picker,
for example in a script, use `--with`:

```sh
bun create solidrt my-app --with router,components
```

Bun is only used for development: it runs the scaffolder, the `sol` CLI and the
dev server. A SolidRT app itself runs on the SolidRT runtime, which embeds its
own JavaScript engine, so Bun is not needed to run or ship the app.
