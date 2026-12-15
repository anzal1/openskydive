FROM debian:bookworm-slim

ENV DEBIAN_FRONTEND=noninteractive \
    DISPLAY=:99 \
    SCREEN=1280x800x24 \
    GTK_MODULES=gail:atk-bridge \
    NO_AT_BRIDGE=0 \
    GNOME_ACCESSIBILITY=1 \
    QT_ACCESSIBILITY=1 \
    LANG=C.UTF-8

RUN apt-get update && apt-get install -y --no-install-recommends \
      xvfb openbox x11vnc novnc websockify \
      mousepad galculator yad \
      at-spi2-core libatk-adaptor python3-pyatspi python3-gi \
      dbus dbus-x11 xdotool ffmpeg \
      fonts-dejavu-core adwaita-icon-theme \
 \
 && dpkg --purge --force-depends nodejs libnode108 \
 && rm -rf /var/lib/apt/lists/* /usr/share/doc /usr/share/man /usr/share/locale

COPY entrypoint.sh /opt/entrypoint.sh
COPY session.sh /opt/session.sh
COPY agent.py /opt/agent.py
RUN chmod +x /opt/entrypoint.sh /opt/session.sh

EXPOSE 6080 7700
VOLUME /out
ENTRYPOINT ["/opt/entrypoint.sh"]
