# License-Identifier: HGL
# Copyright (C) The Usecode Authors (see AUTHORS)

FROM docker.io/library/debian:forky

ENV DEBIAN_FRONTEND=noninteractive \
    HOME=/root \
    USER=root

ENV DEV_CONTAINER=1

# uz and uz-sync from a named build context, the static ones
# make -C lib/uz dist RELEASE=1 builds, e.g.
#   podman build --build-context uz=target/x86_64-unknown-linux-musl/release .
COPY --from=uz uz uz-sync /usr/local/bin/

# Clones the checkout, then builds and installs it with what it needs.
RUN uz sync -t usecode -d

WORKDIR /root/src/github.com/evgnomon/usecode
CMD ["bash"]
