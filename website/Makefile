# Static docs website: ../docs and the package docs -> dist/site/, built by a
# flux script (see okf/plans/website.md). Needs the host flux binary in
# $(SOLIDRT_HOME)/dist (make runtime from the repo root).
#
# make build  renders the site into dist/site/
# make check  builds it and writes nothing: fails on an error in the docs. The
#             pre-commit hook runs it
# make dev    serves it on PORT from memory, rebuilding it and reloading the
#             browser on every change to its sources

SOLIDRT_HOME ?= $(abspath $(CURDIR)/..)

include $(SOLIDRT_HOME)/packages/cli/runtime/platform.mk

# Port of the dev server.
PORT ?= 3000
# Exit status of the dev server asking to be re-bundled and started again,
# after a change to the generator itself (RESTART_EXIT in src/build.ts).
RESTART_EXIT = 75

BUNDLE = bun $(SOLIDRT_HOME)/packages/cli/bin/sol bundle --flux src/build.ts
FLUX = $(HOST_DIST)/flux$(HOST_EXT)
GENERATOR = $(FLUX) dist/bundle/build.flux.js

build:
	bun install
	$(BUNDLE)
	$(GENERATOR)

check:
	$(BUNDLE)
	$(GENERATOR) --check

# Whether `make check` can run in this checkout: the flux binary is built and
# the packages are installed.
can-check:
	@test -x $(FLUX) && test -d node_modules

dev:
	bun install
	while $(BUNDLE) && { $(GENERATOR) --dev $(PORT); [ $$? -eq $(RESTART_EXIT) ]; }; do :; done

clean:
	rm -rf dist

.PHONY: build check can-check dev clean
