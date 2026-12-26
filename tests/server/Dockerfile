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
