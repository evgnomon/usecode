# License-Identifier: HGL
# Copyright (C) The Usecode Authors (see AUTHORS)

IMAGE ?= localhost/usecode-base
# The registry to push to, else registry_host from the user config.
REGISTRY ?=
TAG ?= $(shell git rev-parse --short HEAD)
# The uz release mise installs in the image: the newest v* tag.
UZ_VERSION ?= $(shell git describe --tags --match 'v*' --abbrev=0 2>/dev/null | sed 's/^v//')

.PHONY: image push

image:
	podman build --network=host --build-arg UZ_VERSION=$(or $(UZ_VERSION),latest) -t $(IMAGE):$(TAG) -f Containerfile .

push: image
	./scripts/push.sh $(IMAGE) $(TAG) $(REGISTRY)
