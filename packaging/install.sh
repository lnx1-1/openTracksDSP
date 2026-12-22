#!/usr/bin/env bash
# openTracksDSP 4x4 — install, update or remove the headless controller on Linux
# (made for Raspberry Pi OS Lite on a Pi Zero 2 W; works on any systemd Linux).
#
#   sudo ./install.sh                       install / update from this folder (release archive unpacked)
#   sudo ./install.sh --from FILE.tar.gz    install / update from a release archive
#   sudo ./install.sh --download            install / update from the newest GitHub release
#   sudo opentracksdsp-update [FILE.tar.gz] update later (same as --update)
#   sudo opentracksdsp-update --rollback    go back to the version before the last update
#   sudo opentracksdsp-update --reset-token make a new token (or --token TEXT, --no-token), no update
#   sudo ./install.sh --uninstall [--purge] remove it (--purge also deletes sessions and settings)
#
# Options for install/update:
#   --port N        web port (default 443 with HTTPS, 80 without)
#   --token TEXT    require this token (default on first install: a random one; kept on updates)
#   --no-token      no token (anyone on the network can control the unit)
#   --https         HTTPS with a self-signed certificate (default); on port 443, port 80 leads to it
#   --http          plain HTTP, not encrypted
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
    --reset-token) mode=token ;;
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
    -h|--help) sed -n '2,20p' "$0" 2>/dev/null | sed 's/^# \{0,1\}//'; exit 0 ;;
    *.tar.gz) from="$1" ;;
    *) die "unknown option $1 (see --help)" ;;
  esac
  shift
done

case "$port" in *[!0-9]*|??????*) die "--port needs a number from 1 to 65535" ;; esac
if [ -n "$port" ] && { [ "$port" -lt 1 ] || [ "$port" -gt 65535 ]; }; then die "--port needs a number from 1 to 65535"; fi
case "$token" in *[!A-Za-z0-9.,:_~+=@%/!?*#-]*) die "--token: use only letters, digits and . , : _ ~ + = @ % / ! ? * # -" ;; esac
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

put_conf() { # the whole settings file, on stdin
  (umask 077; cat >"$CONF.new")
  chown root:$APP "$CONF.new"; chmod 0640 "$CONF.new"; mv -f "$CONF.new" "$CONF"
}

random_token() { head -c 12 /dev/urandom | od -An -tx1 | tr -d ' \n'; }

port_user() { # name of another program that listens on this TCP port (empty: free, or it is ours)
  command -v ss >/dev/null || return 0
  { ss -Hltnp "sport = :$1" 2>/dev/null || true; } | { grep -v "\"$APP\"" || true; } | sed -n '1{s/.*users:(("\([^"]*\)".*/\1/p;t;s/.*/another program/p}'
}

read_opts() { # HOST PORT TLS REDIR EXTRA from the service options in $1
  HOST="" PORT="" TLS=0 REDIR="" EXTRA=""
  local w a=()
  read -r -a a <<<"$1" || true
  set -- "${a[@]}"
  while [ $# -gt 0 ]; do
    w="$1"; shift
    case "$w" in
      --bind) HOST="${1%:*}" PORT="${1##*:}"; [ $# -eq 0 ] || shift ;;
      --redirect) REDIR="${1:-}"; [ $# -eq 0 ] || shift ;;
      --https) TLS=1 ;;
      *) EXTRA="$EXTRA $w" ;;       # --id 2, --rew ... added by hand: kept
    esac
  done
}

plan_conf() { # decides address, port, HTTPS and token; changes nothing yet
  local old_port old_tls had=0 u moved=0
  if [ -f "$CONF" ]; then had=1; fi
  read_opts "$(conf_get OPENTRACKSDSP_OPTS)"
  old_port="$PORT" old_tls="$TLS"
  if [ "$had" = 0 ]; then TLS=1; fi
  # 0.1.0 used port 8080 without HTTPS; settings nobody changed since move to the new standard ports
  if [ "$had" = 1 ] && [ -z "$(conf_get OTD_CONF)" ] && [ "$PORT" = 8080 ] && [ -z "$port$https" ]; then
    PORT="" TLS=1 moved=1
  fi
  # the standard ports say by themselves which kind is meant
  if [ -z "$https" ]; then case "$port" in 80) TLS=0 ;; 443) TLS=1 ;; esac; fi
  if [ -n "$https" ] && [ "$https" != "$TLS" ]; then
    # HTTPS switched: from one standard port to the other, a port of your own stays
    case "$PORT" in 80|443) PORT="" ;; esac
    TLS="$https"
  fi
  if [ -n "$port" ]; then PORT="$port"; fi
  if [ -z "$PORT" ]; then
    if [ "$TLS" = 1 ]; then PORT=443; else PORT=80; fi
  fi
  if [ -z "$HOST" ]; then HOST=0.0.0.0; fi
  if [ "$PORT" != "$old_port" ]; then
    u="$(port_user "$PORT")"
    if [ -n "$u" ] && [ "$moved" = 1 ]; then
      warn "port $PORT is used by $u: the web page stays on port 8080"
      PORT=8080 TLS="$old_tls" moved=0
    elif [ -n "$u" ]; then
      die "port $PORT is used by $u. Choose another one, e.g. --port 8443"
    fi
  fi
  REDIR=""
  if [ "$TLS" = 1 ] && [ "$PORT" = 443 ]; then
    u="$(port_user 80)"
    if [ -n "$u" ]; then warn "port 80 is used by $u: addresses must be typed with https://"
    else REDIR="$HOST:80"; fi
  fi
  if [ "$moved" = 1 ]; then say "the web page moves from port 8080 to the standard ports (https, 443 and 80); --http --port 8080 brings the old address back"; fi
  if [ "$notoken" -eq 1 ]; then TOKEN=""
  elif [ -n "$token" ]; then TOKEN="$token"
  elif [ "$had" = 1 ]; then TOKEN="$(conf_get OPENTRACKSDSP_TOKEN)"
  else TOKEN="$(random_token)"; fi
}

write_conf() {
  local o="--bind $HOST:$PORT"
  if [ "$TLS" = 1 ]; then o="$o --https"; fi
  if [ -n "$REDIR" ]; then o="$o --redirect $REDIR"; fi
  put_conf <<EOF
# $NAME service settings. After a change: sudo systemctl restart $APP
# Token the web page and the API ask for (empty = none: anyone on the network may control the unit).
# A token set on the web page is kept in $DATA and counts until the one here is changed.
OPENTRACKSDSP_TOKEN="$TOKEN"
# --redirect: plain HTTP there only sends browsers to the HTTPS address.
# More options can be added, e.g. --id 2, --link serial:/dev/ttyUSB0, --rew 192.168.1.20:4735
OPENTRACKSDSP_OPTS="$o$EXTRA"
# GitHub repository (OWNER/NAME) that "sudo opentracksdsp-update" downloads releases from
OTD_REPO="$repo"
# layout of this file (used by the installer)
OTD_CONF="2"
EOF
}

self_addr() { case "$HOST" in ""|0.0.0.0) echo 127.0.0.1 ;; *) echo "$HOST" ;; esac; }

wait_up() { # true when the web server answers
  local scheme=http i code end=$((SECONDS + 45))
  if [ "$TLS" = 1 ]; then scheme=https; fi
  for i in $(seq 1 45); do
    [ "$SECONDS" -ge "$end" ] && break
    if command -v curl >/dev/null; then
      code="$(curl -sk --noproxy '*' --connect-timeout 2 --max-time 4 -o /dev/null -w '%{http_code}' "$scheme://$(self_addr):$PORT/api/status" || true)"
      case "$code" in 200|401) return 0 ;; esac
    else
      systemctl is-active --quiet $APP && [ "$i" -gt 5 ] && return 0
    fi
    sleep 1
  done
  return 1
}

show_access() {
  local scheme=http q="" p="" ip host t code web=0
  if [ "$TLS" = 1 ]; then scheme=https; fi
  case "$scheme$PORT" in http80|https443) ;; *) p=":$PORT" ;; esac
  # (0.1.0, after a rollback, does not know tokens set on the web page)
  if [ -f "$DATA/web-token.json" ] && [ -n "$(conf_get OTD_CONF)" ]; then web=1; fi
  t="$(conf_get OPENTRACKSDSP_TOKEN)"
  if [ "$web" = 0 ] && [ -n "$t" ]; then
    case "$t" in *[!A-Za-z0-9._~-]*) ;; *) q="/?token=$t" ;; esac   # other signs would need encoding
  fi
  host="$(hostname)"
  echo
  say "$NAME is running. Open in a browser on the same network:"
  echo "      $scheme://$host.local$p$q"
  for ip in $(hostname -I 2>/dev/null); do
    case "$ip" in *:*) continue ;; esac
    echo "      $scheme://$ip$p$q"
  done
  if [ "$web" = 1 ]; then echo "    (it asks for the token that was set on the web page; forgotten: sudo $APP-update --reset-token)"
  elif [ -n "$t" ]; then echo "    (the token is in $CONF; the page remembers it, and can change it)"
  else warn "no token: everyone on the network can control the unit"; fi
  if [ "$TLS" = 1 ]; then echo "    (self-signed certificate: the browser warns once - choose Advanced, continue)"; fi
  if [ -n "$REDIR" ] && command -v curl >/dev/null; then
    code="$(curl -s --noproxy '*' --connect-timeout 2 --max-time 4 -o /dev/null -w '%{http_code}' "http://$(self_addr)/" || true)"
    [ "$code" = 307 ] || warn "port 80 does not answer: type the addresses with https://"
  fi
  echo "    Logs: journalctl -u $APP -f     Update: sudo $APP-update     Status: systemctl status $APP"
}

keep_previous() { # program, service and settings of the running version, for going back
  [ -x "$BIN" ] || return 0
  rm -f "${LIB:?}/conf.prev" "${LIB:?}/service.prev"
  cp -f "$BIN" "$LIB/$APP.prev"
  if [ -f "$CONF" ]; then (umask 077; cat "$CONF" >"$LIB/conf.prev"); fi
  if [ -f "$UNIT" ]; then cp -f "$UNIT" "$LIB/service.prev"; fi
}

go_back() { # an older program does not know newer options, so all three go back together
  local t
  put 0755 "$LIB/$APP.prev" "$BIN"
  if [ -f "$LIB/service.prev" ]; then put 0644 "$LIB/service.prev" "$UNIT"; systemctl daemon-reload; fi
  if [ -f "$LIB/conf.prev" ]; then
    t="$(conf_get OPENTRACKSDSP_TOKEN)"            # the token may have been changed since: it stays
    { grep -v '^OPENTRACKSDSP_TOKEN=' "$LIB/conf.prev"; printf 'OPENTRACKSDSP_TOKEN="%s"\n' "$t"; } | put_conf
  fi
  restart_service
  read_opts "$(conf_get OPENTRACKSDSP_OPTS)"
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
  keep_previous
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
    go_back
    if wait_up; then show_access; else warn "it does not answer; see: journalctl -u $APP -n 50"; exit 1; fi
    exit 0 ;;
  token)
    [ -f "$CONF" ] || die "$NAME is not installed yet: run install.sh"
    [ -z "$port$https" ] || die "--reset-token changes only the token: set the port or HTTPS in a second run"
    case " $(conf_get OPENTRACKSDSP_OPTS) " in *" --token "*) die "OPENTRACKSDSP_OPTS in $CONF has a --token of its own, which comes first: remove it there" ;; esac
    if [ "$notoken" -eq 1 ]; then token=""; elif [ -z "$token" ]; then token="$(random_token)"; fi
    { grep -v '^OPENTRACKSDSP_TOKEN=' "$CONF"; printf 'OPENTRACKSDSP_TOKEN="%s"\n' "$token"; } | put_conf
    rm -f "${DATA:?}/web-token.json"
    say "new token set"
    restart_service
    read_opts "$(conf_get OPENTRACKSDSP_OPTS)"
    if wait_up; then show_access; else warn "it does not answer; see: journalctl -u $APP -n 50"; exit 1; fi
    exit 0 ;;
esac

[ -z "$repo" ] && repo="$(conf_get OTD_REPO)"
[ -z "$repo" ] && repo="$DEFAULT_REPO"
[ "$mode" = update ] && [ -z "$from" ] && [ "$download" -eq 0 ] && download=1
[ "$mode" = update ] && [ ! -x "$BIN" ] && die "$NAME is not installed yet: run install.sh"
get_source
check_binary "$src/$APP"
old_version="$([ -x "$BIN" ] && ver "$BIN" || true)"

plan_conf
install_files
write_conf
# a token given now replaces one set on the web page
if [ -n "$token" ] || [ "$notoken" -eq 1 ]; then rm -f "${DATA:?}/web-token.json"; fi
systemctl enable $APP >/dev/null 2>&1
restart_service

if wait_up; then
  [ -n "$old_version" ] && say "updated: $old_version -> $(ver "$BIN")"
  show_access
else
  warn "the new version does not answer on port $PORT"
  if [ -n "$old_version" ] && [ -x "$LIB/$APP.prev" ]; then
    warn "going back to $old_version"
    go_back
    wait_up && say "$old_version is running again" || true
  fi
  journalctl -u $APP -n 20 --no-pager 2>/dev/null || true
  exit 1
fi
