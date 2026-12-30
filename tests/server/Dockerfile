# Throwaway servers for tests/deploy.py: systems with systemd and ssh, like those
# from a hosting company.
ARG SYSTEM=debian:13
FROM $SYSTEM AS new
COPY tests/server/setup.sh deploy/caddy.sources deploy/caddy.repo /root/
RUN bash /root/setup.sh new
# systemd has to divide what the container may use. This needs no more rights
# than that, and shows it nothing of the computer it is on.
CMD ["sh", "-c", "mount -o remount,rw /sys/fs/cgroup && exec /sbin/init"]

FROM new AS used
RUN bash /root/setup.sh used

# For a virtual machine: what runs one, and the disk that the makers of the system give to
# hosting companies.
FROM debian:13 AS machine
ARG SYSTEM
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends qemu-system-x86 qemu-utils genisoimage iproute2 curl ca-certificates >/dev/null
RUN set -e; get() { curl -fsSL --proto '=https' --retry 3 "$@"; }; \
  case $SYSTEM in \
    almalinux:*) v=${SYSTEM#*:}; at=https://repo.almalinux.org/almalinux/$v/cloud/x86_64/images; all=CHECKSUM; disk=AlmaLinux-$v-GenericCloud-latest.x86_64.qcow2 ;; \
    fedora:*) v=${SYSTEM#*:}; at=https://dl.fedoraproject.org/pub/fedora/linux/releases/$v/Cloud/x86_64/images; \
      get $at/ >list; name() { grep -oE "\"$1\"" list | head -n 1 | tr -d '"'; }; \
      all=$(name "Fedora-Cloud-[0-9.-]*-x86_64-CHECKSUM"); disk=$(name "Fedora-Cloud-Base-Generic-[0-9.-]*[.]x86_64[.]qcow2") ;; \
    *) echo "There is no virtual machine with $SYSTEM here." >&2; exit 1 ;; \
  esac; \
  get $at/$all >sums; get $at/$disk -o /system.qcow2; \
  sum=$(sha256sum /system.qcow2 | cut -d' ' -f1); grep -F "$disk" sums | grep -qw "$sum" || { echo "$disk is not what it should be." >&2; exit 1; }
COPY tests/server/machine.sh /
ENTRYPOINT ["bash", "/machine.sh"]
