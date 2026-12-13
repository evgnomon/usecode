# License-Identifier: HGL
# Copyright (C) The Usecode Authors (see AUTHORS)

NAME := vm
BIN := uz-vm-local
# The old name, kept for a release so scripts calling it carry on working.
ALIASES := vm
EXTRA_SOURCES := build.rs
PREFIX ?= /usr

include ../rust.mk

.PHONY: dist

# The base images uz-vm-local starts VMs from, one deb each.
dist:
	@$(MAKE) -C images dist
