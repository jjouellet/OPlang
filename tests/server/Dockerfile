# Throwaway servers for tests/deploy.py: systems with systemd and ssh, like those
# from a hosting company.
ARG SYSTEM=debian:13
FROM $SYSTEM AS new
# Images are told not to start services, and to throw away what they download.
RUN rm -f /usr/sbin/policy-rc.d /etc/apt/apt.conf.d/docker-clean && apt-get update -qq \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq systemd systemd-sysv dbus openssh-server sudo ca-certificates >/dev/null
COPY deploy/caddy.sources /etc/apt/sources.list.d/
# What `deploy` installs is only downloaded, but what that needs is there already.
# Otherwise each test would spend half a minute on it.
RUN export DEBIAN_FRONTEND=noninteractive && apt-get update -qq && apt-get install -y -qq --download-only postgresql caddy curl >/dev/null \
 && apt-get install -y -qq $(apt-get install -s postgresql caddy curl | sed -n 's/^Inst \([^ ]*\).*/\1/p' | grep -v '^postgresql\|^caddy$\|^curl$') >/dev/null \
 && mv /etc/apt/sources.list.d/caddy.sources /root/
# systemd has to divide what the container may use. This needs no more rights
# than that, and shows it nothing of the computer it is on.
CMD ["sh", "-c", "mount -o remount,rw /sys/fs/cgroup && exec /sbin/init"]

FROM new AS used
RUN mv /root/caddy.sources /etc/apt/sources.list.d/ && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq postgresql caddy curl ufw >/dev/null
