# syntax=docker/dockerfile:1.7
# openskydive demo: a tiny Linux desktop in a browser tab, with osd-app running in it.
# Debian 13 slim (see demo/README.md for why not Alpine). One runtime stage with only what the
# desktop needs.

# osd-app itself is built on GitHub's free runners (.github/workflows/linux-demo-binary.yml), because
# compiling the Rune overlay needs more memory than a default Colima VM has. run.sh downloads the
# newest build into bin/ before this image is built.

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

COPY bin/osd-app /usr/local/bin/osd-app
COPY entry.sh /usr/local/bin/demo-entry
COPY files/ /opt/demo/
RUN chmod +x /usr/local/bin/demo-entry /opt/demo/*.sh
USER sky
ENV HOME=/home/sky
EXPOSE 6080
ENTRYPOINT ["/usr/local/bin/demo-entry"]
