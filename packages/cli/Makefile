# The prebuilt dev server bundle a published CLI ships (dist/server.js,
# listed in package.json "files"; the release workflow builds it before
# publishing). A checkout does not need it: sol bundles the server per
# launch when the file is absent (src/main.ts), and a stale local copy
# would shadow every server edit, so never leave one around.
#
# The server (src/server/) is a flux script; the flux binary runs one plain
# JS file, so its TypeScript modules are bundled into one. The browser
# target keeps node builtins out; the flux: capability modules stay external
# (the runtime provides them). The modules both scripts import from outside
# their folders are prerequisites too (STAGE_DEPS, SERVER_DEPS), or an edit
# to one leaves a stale bundle.

STAGE_DEPS = $(wildcard src/stage/*.ts) src/tool/pick.ts src/lib/sol-command.ts ../core/src/convert.ts $(wildcard src/types/*.d.ts)
SERVER_DEPS = $(wildcard src/server/*.ts) src/lib/window-size.ts $(STAGE_DEPS)

dist/server.js: $(SERVER_DEPS)
	bun build src/server/main.ts --target=browser --format=esm --external 'flux:*' --outfile $@

# The asset stage (src/stage/), the flux script `sol assets` and the build
# flows run (lib/assets.ts), shipped prebuilt for the same reason and with
# the same rule: a checkout builds it per run, so never leave a local copy.
dist/stage.js: $(STAGE_DEPS)
	bun build src/stage/main.ts --target=browser --format=esm --external 'flux:*' --outfile $@

# The dev console (apps/console) a published CLI ships pre-compiled: one
# .solapp (manifest + bytecode + assets, no runner; `sol pack --app`) that
# `sol console` hands to the platform package's solidrt runner. `sol console`
# never builds, so a checkout runs this after console edits. The packages it
# bakes in are prerequisites for the reason the player bundle lists them
# (lattice/Makefile): a core/components surface change otherwise leaves a
# stale pack importing a runtime export that no longer exists, failing at
# module link on engine start. The root bun.lock stands in for the inlined
# third-party deps (solid-js).
CONSOLE := ../../apps/console
CONSOLE_DEPS = $(wildcard ../core/src/*.ts*) $(wildcard ../components/src/*.ts*) $(wildcard ../../bun.lock)

.PHONY: console
console: dist/console.solapp

dist/console.solapp: $(wildcard $(CONSOLE)/src/*) $(wildcard $(CONSOLE)/assets/*) $(CONSOLE)/package.json $(CONSOLE_DEPS)
	cd $(CONSOLE) && bun $(CURDIR)/bin/sol pack --app -o $(CURDIR)/$@

# The package demos (packages/*/demos/, one project per package) the CLI
# ships pre-bundled, so every install has every demo without installing the
# packages themselves. dist/demos/<pkg>/ is that project as the dev server
# serves it: its package.json (identity) and assets/ as built (`sol assets
# --output`: converted where a tool is bound, so `sol demo` serves them
# with --raw-assets and needs no tool installed), and per demo a
# <slug>/<slug>.sol.js bundle (`sol bundle`; a dir per demo because a
# bundle run owns its output's isolates/). `sol demo` starts the ordinary
# dev server on it with a client, so a demo shows up in the console like
# any app. Bundling needs only bun. The package.json is written last, so it
# stamps a complete build; the demoed package's src/ is a prerequisite
# because a demo of a changed package must not go stale.
DEMO_PACKAGES := $(patsubst ../%/demos/package.json,%,$(wildcard ../*/demos/package.json))

.PHONY: demos
demos: $(DEMO_PACKAGES:%=dist/demos/%/package.json)

.SECONDEXPANSION:
dist/demos/%/package.json: ../%/demos/package.json $$(wildcard ../$$*/demos/src/*.tsx) $$(wildcard ../$$*/demos/assets/*) $$(wildcard ../$$*/src/*)
	rm -rf $(@D)
	mkdir -p $(@D)
	cd ../$*/demos && bun $(CURDIR)/bin/sol assets --output $(CURDIR)/$(@D)
	for demo in ../$*/demos/src/*.tsx; do \
	  slug=$$(basename $$demo .tsx); \
	  (cd ../$*/demos && bun $(CURDIR)/bin/sol bundle src/$$slug.tsx --project -o $(CURDIR)/$(@D)/$$slug) || exit 1; \
	done
	cp ../$*/demos/package.json $@

.PHONY: clean
clean:
	rm -rf dist/server.js dist/stage.js dist/console.solapp dist/demos
