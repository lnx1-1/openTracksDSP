#!/usr/bin/env bash
# openTracksDSP 4x4 — install, update or remove the headless controller on Linux
# (made for Raspberry Pi OS Lite on a Pi Zero 2 W; works on any systemd Linux).
#
#   sudo ./install.sh                       install / update from this folder (release archive unpacked)
#   sudo ./install.sh --from FILE.tar.gz    install / update from a release archive
#   sudo ./install.sh --download            install / update from the newest GitHub release
#   sudo opentracksdsp-update [FILE.tar.gz] update later (same as --update)
#   sudo opentracksdsp-update --rollback    go back to the version before the last update
#   sudo ./install.sh --uninstall [--purge] remove it (--purge also deletes sessions and settings)
#
# Options for install/update:
#   --port N        web port (default 8080)
#   --token TEXT    require this token (default on first install: a random one; kept on updates)
#   --no-token      no token (anyone on the network can control the unit)
#   --https         serve HTTPS with a self-signed certificate
#   --http          plain HTTP again
#   --repo OWNER/NAME   GitHub repository for --download (or set OTD_REPO)
set -euo pipefail

APP=opentracksdsp
NAME="openTracksDSP 4x4"
# the GitHub repository releases are downloaded from (--repo, or OTD_REPO, or the one saved at install)
DEFAULT_REPO="lnx1-1/openTracksDSP"
BIN=/usr/local/bin/$APP
LIB=/usr/local/lib/$APP
CONF=/etc/default/$APP
UNIT=/etc/systemd/system/$APP.service
RULES=/etc/udev/rules.d/99-$APP.rules
DATA=/var/lib/$APP

say()  { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33mwarning:\033[0m %s\n' "$*" >&2; }
die()  { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

here="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" 2>/dev/null && pwd || echo /tmp)"
mode=install from="" download=0 port="" token="" notoken=0 https="" repo="${OTD_REPO:-}" purge=0
while [ $# -gt 0 ]; do
  case "$1" in
    --update) mode=update ;;
    --rollback) mode=rollback ;;
    --uninstall) mode=uninstall ;;
    --purge) purge=1 ;;
    --from) from="${2:?--from needs a file}"; shift ;;
    --download) download=1 ;;
    --port) port="${2:?--port needs a number}"; shift ;;
    --token) token="${2:?--token needs a text}"; shift ;;
    --no-token) notoken=1 ;;
    --https) https=1 ;;
    --http) https=0 ;;
    --repo) repo="${2:?--repo needs OWNER/NAME}"; shift ;;
    -h|--help) sed -n '2,24p' "$0" 2>/dev/null | sed 's/^# \{0,1\}//'; exit 0 ;;
    *.tar.gz) from="$1" ;;
    *) die "unknown option $1 (see --help)" ;;
  esac
  shift
done

[ "$(id -u)" -eq 0 ] || die "run it with sudo"
command -v systemctl >/dev/null || die "this installer needs systemd"

arch() {
  case "$(uname -m)" in
    aarch64|arm64) echo aarch64 ;;
    armv7l|armv7*|armv8l) echo armv7 ;;
    x86_64|amd64) echo x86_64 ;;
    armv6l) die "ARMv6 (Pi Zero / Pi 1) is not supported: use a Pi Zero 2 W or newer" ;;
    *) die "no build for $(uname -m)" ;;
  esac
}

fetch() { # url file
  if command -v curl >/dev/null; then curl -fsSL --retry 3 --connect-timeout 15 -o "$2" "$1"
  elif command -v wget >/dev/null; then wget -q -T 30 -O "$2" "$1"
  else die "needs curl or wget to download"; fi
}

# ---- where the new program comes from: a folder, an archive or GitHub -> sets $src (a folder)
work=""
cleanup() { if [ -n "$work" ]; then rm -rf "$work"; fi; }
trap cleanup EXIT
get_source() {
  if [ -n "$from" ]; then
    [ -f "$from" ] || die "no such file: $from"
  elif [ "$download" -eq 1 ] || [ ! -x "$here/$APP" ]; then
    [ -n "$repo" ] || die "no program next to this script and no GitHub repository known: use --from FILE.tar.gz, or --repo OWNER/NAME"
    work="$(mktemp -d)"
    from="$work/$APP.tar.gz"
    url="${OTD_BASE_URL:-https://github.com}/$repo/releases/latest/download/$APP-linux-$(arch).tar.gz"
    say "downloading $url"
    fetch "$url" "$from" || die "download failed"
  else
    src="$here"
    return
  fi
  [ -n "$work" ] || work="$(mktemp -d)"
  tar -xzf "$from" -C "$work" || die "not a release archive: $from"
  src="$(dirname "$(find "$work" -maxdepth 3 -type f -name "$APP" | head -1)")"
  [ -x "$src/$APP" ] || die "the archive has no $APP program"
}

ver() { "$1" --version 2>/dev/null | head -1; }

check_binary() { # it must be this program, and run on this machine
  case "$(ver "$1")" in
    "$APP "*) ;;
    "") die "$1 does not run on this machine ($(uname -m)); wrong archive?" ;;
    *) die "$1 is not $NAME" ;;
  esac
}

restart_service() { # never stops the script: whether it works is checked by wait_up
  systemctl reset-failed $APP 2>/dev/null || true
  systemctl restart $APP 2>/dev/null || true
}

conf_get() { [ -f "$CONF" ] && sed -n "s/^$1=\"\{0,1\}\([^\"]*\)\"\{0,1\}$/\1/p" "$CONF" | tail -1 || true; }

write_conf() {
  local old_token old_opts p tls
  old_token="$(conf_get OPENTRACKSDSP_TOKEN)"
  old_opts="$(conf_get OPENTRACKSDSP_OPTS)"
  p="$port"; [ -z "$p" ] && p="$(printf '%s' "$old_opts" | sed -n 's/.*--bind [^ ]*:\([0-9]*\).*/\1/p')"; [ -z "$p" ] && p=8080
  tls="$https"; [ -z "$tls" ] && { printf '%s' "$old_opts" | grep -q -- --https && tls=1 || tls=0; }
  if [ "$notoken" -eq 1 ]; then token=""
  elif [ -z "$token" ]; then
    if [ -f "$CONF" ]; then token="$old_token"
    else token="$(head -c 12 /dev/urandom | od -An -tx1 | tr -d ' \n')"; fi
  fi
  umask 027
  cat >"$CONF" <<EOF
# $NAME service settings. After a change: sudo systemctl restart $APP
# Token the web page and the API ask for (empty = none: anyone on the network may control the unit).
OPENTRACKSDSP_TOKEN="$token"
# More options, e.g. --https, --id 2, --link serial:/dev/ttyUSB0, --rew 192.168.1.20:4735
OPENTRACKSDSP_OPTS="--bind 0.0.0.0:$p$([ "$tls" = 1 ] && printf ' --https')"
# GitHub repository (OWNER/NAME) that "sudo opentracksdsp-update" downloads releases from
OTD_REPO="$repo"
EOF
  chown root:$APP "$CONF"; chmod 0640 "$CONF"
  PORT="$p" TLS="$tls"
}

wait_up() { # true when the web server answers
  local scheme=http i
  [ "${TLS:-0}" = 1 ] && scheme=https
  local end=$((SECONDS + 45))
  for i in $(seq 1 45); do
    [ "$SECONDS" -ge "$end" ] && break
    if command -v curl >/dev/null; then
      code="$(curl -sk --connect-timeout 2 --max-time 4 -o /dev/null -w '%{http_code}' "$scheme://127.0.0.1:${PORT:-8080}/api/status" || true)"
      case "$code" in 200|401) return 0 ;; esac
    else
      systemctl is-active --quiet $APP && [ "$i" -gt 5 ] && return 0
    fi
    sleep 1
  done
  return 1
}

show_access() {
  local scheme=http q="" ip host
  [ "${TLS:-0}" = 1 ] && scheme=https
  token="$(conf_get OPENTRACKSDSP_TOKEN)"
  [ -n "$token" ] && q="/?token=$token"
  host="$(hostname)"
  echo
  say "$NAME is running. Open in a browser on the same network:"
  echo "      $scheme://$host.local:${PORT:-8080}$q"
  for ip in $(hostname -I 2>/dev/null); do
    case "$ip" in *:*) continue ;; esac
    echo "      $scheme://$ip:${PORT:-8080}$q"
  done
  [ -n "$token" ] && echo "    (the token is in $CONF; the page remembers it after the first visit)"
  [ "${TLS:-0}" = 1 ] && echo "    (self-signed certificate: the browser warns once - choose Advanced, continue)"
  echo "    Logs: journalctl -u $APP -f     Update: sudo $APP-update     Status: systemctl status $APP"
}

put() { # mode src dest: a new file and a rename, never an overwrite in place (the program may be
         # running, and bash keeps reading this very script while it updates it)
  install -m "$1" "$2" "$3.new" && mv -f "$3.new" "$3"
}

install_files() { # $src -> system
  say "installing $(ver "$src/$APP") for $(arch)"
  id -u $APP >/dev/null 2>&1 || useradd --system --no-create-home --home-dir "$DATA" --shell /usr/sbin/nologin $APP
  getent group dialout >/dev/null && usermod -aG dialout $APP || true   # USB-serial adapters
  mkdir -p "$LIB"
  # keep the running version for --rollback
  [ -x "$BIN" ] && cp -f "$BIN" "$LIB/$APP.prev"
  put 0755 "$src/$APP" "$BIN"
  # the installer and the update command stay on the system
  if [ -f "$src/install.sh" ]; then
    [ "$src/install.sh" -ef "$LIB/install.sh" ] || put 0755 "$src/install.sh" "$LIB/install.sh"
  else
    [ "$0" -ef "$LIB/install.sh" ] || put 0755 "$0" "$LIB/install.sh"
  fi
  printf '#!/bin/sh\n# update %s: no argument = newest GitHub release, or a release archive\nexec %s --update "$@"\n' "$NAME" "$LIB/install.sh" >"/usr/local/bin/$APP-update"
  chmod 0755 "/usr/local/bin/$APP-update"
  install -m 0644 "$src/99-$APP.rules" "$RULES"
  udevadm control --reload-rules 2>/dev/null || true
  udevadm trigger --subsystem-match=hidraw --subsystem-match=usb 2>/dev/null || true
  install -m 0644 "$src/$APP.service" "$UNIT"
  # an older copy run by hand keeps its data in "opendsp-data"/"opentracksdsp-data": not touched
  mkdir -p "$DATA"; chown $APP:$APP "$DATA"; chmod 0750 "$DATA"
  systemctl daemon-reload
}

case "$mode" in
  uninstall)
    say "removing $NAME"
    systemctl disable --now $APP 2>/dev/null || true
    rm -f "$UNIT" "$RULES" "$BIN" "/usr/local/bin/$APP-update" "$CONF"
    rm -rf "$LIB"
    systemctl daemon-reload; udevadm control --reload-rules 2>/dev/null || true
    if [ "$purge" -eq 1 ]; then rm -rf "$DATA"; userdel $APP 2>/dev/null || true; say "sessions and settings deleted"
    else say "sessions and settings are kept in $DATA (use --purge to delete them)"; fi
    exit 0 ;;
  rollback)
    [ -x "$LIB/$APP.prev" ] || die "no earlier version to go back to"
    say "going back to $(ver "$LIB/$APP.prev")"
    cp -f "$BIN" "$LIB/$APP.rolledback" 2>/dev/null || true
    put 0755 "$LIB/$APP.prev" "$BIN"
    restart_service
    PORT="$(conf_get OPENTRACKSDSP_OPTS | sed -n 's/.*--bind [^ ]*:\([0-9]*\).*/\1/p')"
    conf_get OPENTRACKSDSP_OPTS | grep -q -- --https && TLS=1 || TLS=0
    wait_up && say "running again" || warn "it does not answer; see: journalctl -u $APP -n 50"
    exit 0 ;;
esac

[ -z "$repo" ] && repo="$(conf_get OTD_REPO)"
[ -z "$repo" ] && repo="$DEFAULT_REPO"
[ "$mode" = update ] && [ -z "$from" ] && [ "$download" -eq 0 ] && download=1
[ "$mode" = update ] && [ ! -x "$BIN" ] && die "$NAME is not installed yet: run install.sh"
get_source
check_binary "$src/$APP"
old_version="$([ -x "$BIN" ] && ver "$BIN" || true)"

install_files
write_conf
systemctl enable $APP >/dev/null 2>&1
restart_service

if wait_up; then
  [ -n "$old_version" ] && say "updated: $old_version -> $(ver "$BIN")"
  show_access
else
  warn "the new version does not answer on port ${PORT:-8080}"
  if [ -n "$old_version" ] && [ -x "$LIB/$APP.prev" ]; then
    warn "going back to $old_version"
    put 0755 "$LIB/$APP.prev" "$BIN"
    restart_service
    wait_up && say "$old_version is running again" || true
  fi
  journalctl -u $APP -n 20 --no-pager 2>/dev/null || true
  exit 1
fi
