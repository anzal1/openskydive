#!/bin/bash
# One private session bus for everything, so apps, AT-SPI and the agent all see each other.
mkdir -p /out /tmp/.X11-unix
exec dbus-run-session -- /opt/session.sh
