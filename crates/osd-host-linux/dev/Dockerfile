# A small Linux desktop for the live test: Xvfb, a window manager, the AT-SPI bus, two GTK apps, Rust.
# Debian 13 on whatever architecture Docker runs (arm64 on an Apple Silicon Mac under Colima).
FROM debian:trixie-slim

ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates curl build-essential pkg-config git \
        xvfb xauth openbox x11-utils x11-xserver-utils \
        dbus dbus-daemon dbus-x11 at-spi2-core libglib2.0-bin \
        gnome-calculator gedit \
        adwaita-icon-theme fonts-dejavu-core procps \
    && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo PATH=/usr/local/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.99.1

WORKDIR /work
