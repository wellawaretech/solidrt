---
title: Parallel lanes in worktrees without recompiling the workspace
description: How to build and test in several git worktrees at once with the main checkout's warm cargo cache - copy target/ by reflink, then run every build command in a user namespace that binds the worktree over the main checkout's path, with the vendor submodules bound in; recorded from a run of four parallel items on 2026-12-09.
created: 2026-12-19
---

# Parallel lanes in worktrees without recompiling the workspace

A plain `git worktree add` at a second path rebuilds the whole workspace
(alloy, forge, flux, lattice) from scratch: cargo hashes the package path
into every workspace artifact, so a crate at another path is another crate
to it. What worked on 2026-12-09, with four items in parallel, each with
its own review, and the main checkout untouched:

1. **Create the worktree and its branch** as usual, at a path of its own
   (`<wt>`), beside the main checkout (`<repo>`).
2. **Copy the build output by reflink**:
   `cp -a --reflink=always <repo>/target/{debug,release,go} <wt>/target/`.
   On btrfs (or another file system with reflinks) this takes no time and
   no space. Then `bun install --frozen-lockfile` in `<wt>`.
3. **Run every build and test command in a user namespace** that puts the
   worktree at the main checkout's path, so cargo sees the same package
   paths: `unshare -Urm --propagation unchanged`, then inside it:
   - bind `<repo>` at a side path, so the real checkout stays reachable;
   - bind `<wt>` over `<repo>`;
   - bind the real checkout's vendor submodules (`alloy/vendor/msdfgen`,
     `forge/vendor/libvpx`, `opus`, `ogg`, `opusfile`, `basis_universal`)
     over the worktree's empty ones: a worktree has no submodule checkouts,
     and the build scripts panic on an empty vendor directory;
   - set `GIT_DIR` to the real checkout's `.git/worktrees/<name>` and
     `GIT_WORK_TREE` to `<repo>`, so git inside the namespace works on the
     worktree.
   Wrap this in one script that the lane's agents call for every `cargo`,
   `make` and `bun run sol` command. Tell each agent to use it.
4. **Expect one recompile per workspace crate** in each worktree (the
   checkout's file times differ). After that the builds are incremental.
5. **Never `sol run` from a lane.** The dev server registry is keyed by
   project, and a lane at the main checkout's path would clash with the
   maintainer's own server.

6. **Test runs can go side by side**, also of one package in one worktree: each
   `sol test` keeps its files in a folder of its own
   (`packages/cli/src/test/run-dir.ts`). The machine is still shared. The dev
   server tests of `packages/cli` wait a bounded time (3 s for a push), and
   fail when builds fill the machine: run such a file again before you look for
   a cause in the code.

Integrating: the lanes' commits go onto `main` one lane at a time
(GUARDRAILS.md section 4). Before a cherry-pick or merge into the main
checkout, stash the uncommitted files that the commits also touch.
