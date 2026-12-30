#!/bin/bash
# Makes a throwaway server out of the plain image of a system, for the Dockerfile
# next to this. Usage: setup.sh new|used
set -euo pipefail
cd /root
ours="caddy curl restic"
if command -v apt-get >/dev/null; then
  export DEBIAN_FRONTEND=noninteractive
  apt() { apt-get install -y -qq "$@" >/dev/null; }
  if [ "$1" = new ]; then
    # Images are told not to start services, and to throw away what they download.
    rm -f /usr/sbin/policy-rc.d /etc/apt/apt.conf.d/docker-clean
    apt-get update -qq
    apt systemd systemd-sysv dbus openssh-server sudo ca-certificates
    # What `deploy` installs is only downloaded, but what that needs is there
    # already. Otherwise each test would spend half a minute on it.
    cp caddy.sources /etc/apt/sources.list.d/
    apt-get update -qq
    apt --download-only postgresql $ours
    apt $(apt-get install -s postgresql $ours | sed -n 's/^Inst \([^ ]*\).*/\1/p' | grep -v '^postgresql\|^caddy$\|^curl$\|^restic$')
    rm /etc/apt/sources.list.d/caddy.sources
  else
    cp caddy.sources /etc/apt/sources.list.d/
    apt postgresql caddy curl ufw
  fi
else
  dnf() { command dnf -q -y "$@" >/dev/null; }
  # Some come with a small one, and it does not go together with the other.
  ! command -v curl >/dev/null || ours="caddy restic"
  # The same source as in `deploy`, which Fedora does not need.
  modern() { [ -z "$(command dnf -q module list postgresql 2>/dev/null | grep '^postgresql  *16 ')" ] || dnf module "$1" "postgresql${2:-}"; }
  source() { [ -n "$(rpm -E '%{?fedora}')" ] || sed "/^-----BEGIN/,/^-----END/d; s/SYSTEM/epel-$(rpm -E %rhel)/; s/gpgcheck=1/gpgcheck=0/" caddy.repo >/etc/yum.repos.d/oplang-caddy.repo; }
  if [ "$1" = new ]; then
    echo keepcache=1 >>/etc/dnf/dnf.conf
    # Images leave out what takes room, such as other languages.
    dnf install systemd openssh-server openssh-clients sudo ca-certificates procps-ng iproute perl-interpreter perl-IO hostname
    source
    [ -n "$(rpm -E '%{?fedora}')" ] || dnf install epel-release
    modern enable :16
    dnf install --downloadonly postgresql-server $ours
    modern reset
    rm -f /etc/yum.repos.d/oplang-caddy.repo
    systemctl enable sshd >/dev/null 2>&1
    # In a container, this keeps everyone but root from signing in.
    chmod 400 /etc/shadow
  else
    source
    # Only with this there first, SELinux watches over Caddy. Servers of hosting companies do not
    # have it, so the new one is without.
    [ ! -e /sys/fs/selinux/enforce ] || dnf install policycoreutils-python-utils
    modern enable :16
    dnf install postgresql-server ${ours% restic} firewalld
    rm -f /etc/yum.repos.d/oplang-caddy.repo
    systemctl enable postgresql caddy firewalld >/dev/null 2>&1
    PGSETUP_INITDB_OPTIONS='--encoding=UTF8 --locale=C.UTF-8' runuser -u postgres -- sh -c 'cd / && initdb --encoding=UTF8 --locale=C.UTF-8 -A peer -D /var/lib/pgsql/data' >/dev/null
  fi
fi
