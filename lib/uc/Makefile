# License-Identifier: HGL
# Copyright (C) The Usecode Authors (see AUTHORS)

ROOT_DIR ?= $(abspath ../..)
SOURCES := $(shell find src tests -type f) build.rs $(ROOT_DIR)/lib/version.rs Cargo.toml $(ROOT_DIR)/Cargo.lock
include $(ROOT_DIR)/lib/profile.mk
# build builds for the host, without --target, so uc shares target/$(PROFILE)
# and its compiled dependencies with the other crates. deb and dist build the
# static musl binaries that ship, for the machine's own arch;
# TARGET=aarch64-unknown-linux-musl cross-builds them (and build) for arm.
TARGET ?=
DIST_TARGET := $(or $(TARGET),$(shell uname -m)-unknown-linux-musl)
ARCH := $(firstword $(subst -, ,$(DIST_TARGET)))
BINS := uc uc-secret-encrypt uc-secret-decrypt uc-sync uc-kube-sync uc-image-push uc-image-pull uc-secret \
	uc-image uc-secret-cert uc-deb uc-db uc-net uc-daemon uc-vm uc-new \
	uc-agent uc-profile uc-terminal uc-mail uc-mail-configure uc-mail-settings uc-mail-domain uc-mail-account uc-mail-pull uc-mail-view uc-mail-send uc-dns uc-fs uc-kube-logs uc-kube-usage uc-forward uc-workspace uc-ci uc-try
OUT_DIR := $(ROOT_DIR)/target/$(TARGET:%=%/)$(PROFILE)
OUTPUTS := $(addprefix $(OUT_DIR)/,$(BINS))
DIST_OUTPUTS := $(addprefix $(ROOT_DIR)/target/$(DIST_TARGET)/$(PROFILE)/,$(BINS))
DESTDIR ?= /
PREFIX ?= /usr/local
BIN_DIR := $(DESTDIR)$(patsubst /%,%,$(PREFIX))/bin
INSTALLED := $(addprefix $(BIN_DIR)/,$(BINS))
# Former standalone tools that uc-secret still answers to by name.
SECRET_ALIASES := getsecret keychain rchain ghchain ensure_secret ensure_vault rotate_keychain_pass
INSTALLED_ALIASES := $(addprefix $(BIN_DIR)/,$(SECRET_ALIASES))
VERSION ?= $(shell git describe --tags --match 'v*' --abbrev=0 2>/dev/null | sed 's/^v//')
DEB_ROOT := $(CURDIR)/pkg/debian

.PHONY: all build check install uninstall test lint fmt deb dist publish clean ci-image ci-push

all: build

build: $(OUTPUTS)

$(OUTPUTS) &: $(SOURCES)
	@$(CARGO) build -p uc --profile $(PROFILE) $(TARGET:%=--target %)
	@touch $(OUTPUTS)

install: $(INSTALLED) $(INSTALLED_ALIASES)

$(INSTALLED): $(BIN_DIR)/%: $(OUT_DIR)/%
	@install -d $(@D)
	@install -m 0755 $< $@

$(INSTALLED_ALIASES): $(BIN_DIR)/uc-secret
	@ln -sf uc-secret $@

check:
	@cargo fmt -p uc --check
	@$(CARGO) clippy -p uc --all-targets -- -D warnings
	@$(CARGO) test -p uc

test:
	@$(CARGO) test -p uc

lint:
	@$(CARGO) clippy -p uc --all-targets -- -D warnings

fmt:
	@cargo fmt -p uc

# One package for uc and all its commands: the uc-* binaries built here and
# by every lib/* crate (deb-stage in lib/rust.mk), packed by the uc just
# built, so uc deb runs the uc-deb-build next to it.
deb:
	@$(MAKE) --no-print-directory build TARGET=$(DIST_TARGET)
	@rm -rf $(DEB_ROOT)
	@install -d $(DEB_ROOT)/usr/bin
	@install -m 0755 $(DIST_OUTPUTS) $(DEB_ROOT)/usr/bin
	@cd $(ROOT_DIR) && DEB_ROOT=$(DEB_ROOT) MAKE=$(MAKE) ./scripts/each_lib.sh deb-stage
	@$(DEB_ROOT)/usr/bin/uc deb build -v "$(VERSION)" -o $(ROOT_DIR)/dist

# uc-ARCH-linux.tar.gz too, the same commands in bin/, for mise
# (github:evgnomon/usecode) and anywhere a .deb won't do.
dist: deb
	@tar -C $(DEB_ROOT)/usr --owner=0 --group=0 -czf $(ROOT_DIR)/dist/uc-$(ARCH)-linux.tar.gz bin

publish: dist
	@cd $(ROOT_DIR) && $(DEB_ROOT)/usr/bin/uc deb publish

# The image of `uc ci`'s controller, with the static uc-ci in it, and its
# push to the cluster's registry (REGISTRY, else registry_host).
CI_IMAGE ?= localhost/usecode-ci
TAG ?= $(shell git rev-parse --short HEAD)
REGISTRY ?=

ci-image:
	@$(CARGO) build -p uc --bin uc-ci --profile $(PROFILE) --target $(DIST_TARGET)
	@./scripts/ci-image.sh build $(ROOT_DIR)/target/$(DIST_TARGET)/$(PROFILE)/uc-ci $(CI_IMAGE) $(TAG)

ci-push: ci-image
	@./scripts/ci-image.sh push $(CI_IMAGE) $(TAG) $(REGISTRY)

uninstall:
	@rm -f $(INSTALLED) $(INSTALLED_ALIASES)

clean:
	@$(CARGO) clean -p uc
