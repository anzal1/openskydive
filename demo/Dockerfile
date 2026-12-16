# syntax=docker/dockerfile:1.7
# openskydive demo: a tiny Linux desktop in a browser tab, with osd-app running in it.
# Debian 13 slim (see demo/README.md for why not Alpine). Two stages: build osd-app, then a
# runtime with only what the desktop needs.

# ---- build ---------------------------------------------------------------------------------------
FROM debian:trixie-slim AS build
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates curl git build-essential pkg-config cmake clang mold \
        libxkbcommon-dev libwayland-dev libx11-dev libxcb1-dev libxcb-xkb-dev libxkbcommon-x11-dev \
        libxi-dev libxrandr-dev libxcursor-dev libdbus-1-dev libfontconfig-dev libvulkan-dev \
    && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo PATH=/usr/local/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.99.1

WORKDIR /src
COPY ws/ /src/
# The registry, git checkouts and the target folder live in cache mounts, so a rebuild after a
# source edit only recompiles what changed. Opt level 0 and one job keep rustc under the 4 GB a
# default Colima VM has (rune at opt level 1 to 3 was OOM-killed there); the overlay is software-rendered anyway. The binary is copied out because mounts are not kept.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/cache/target \
    CARGO_TARGET_DIR=/cache/target CARGO_BUILD_JOBS=1 CARGO_PROFILE_RELEASE_OPT_LEVEL=0 CARGO_PROFILE_RELEASE_CODEGEN_UNITS=256 \
    nice -n 15 cargo build --release -p osd-app --features linux \
    && install -D /cache/target/release/osd-app /out/osd-app && strip /out/osd-app

# ---- runtime -------------------------------------------------------------------------------------
FROM debian:trixie-slim AS runtime
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
        tigervnc-standalone-server novnc websockify openbox tint2 picom xdotool x11-utils x11-xserver-utils scrot \
        dbus dbus-daemon dbus-x11 at-spi2-core libglib2.0-bin procps \
        mesa-vulkan-drivers libvulkan1 libgl1-mesa-dri libegl1 libxkbcommon0 libxkbcommon-x11-0 libfontconfig1 \
        gedit gnome-calculator pcmanfm firefox-esr \
        adwaita-icon-theme fonts-dejavu-core ca-certificates \
    && rm -rf /var/lib/apt/lists/* /usr/share/doc /usr/share/man /usr/share/locale/*/LC_MESSAGES/*.mo \
    && useradd -m -s /bin/bash -u 1000 sky

COPY --from=build /out/osd-app /usr/local/bin/osd-app
COPY entry.sh /usr/local/bin/demo-entry
COPY files/ /opt/demo/
RUN chmod +x /usr/local/bin/demo-entry /opt/demo/*.sh
USER sky
ENV HOME=/home/sky
EXPOSE 6080
ENTRYPOINT ["/usr/local/bin/demo-entry"]
