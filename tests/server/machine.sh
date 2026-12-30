#!/bin/bash
# Runs a virtual machine in a container, for tests/deploy.sh, because only one with a Linux of its
# own can have SELinux on. It gets the address that the container has.
# Usage: machine.sh what-is-on-its-disk [the file that keeps what changes]
set -eu
disk=${2:-/disk.qcow2}
qemu-img create -q -f qcow2 -F qcow2 -b "$1" "$disk" 20G
address=$(ip -4 -o addr show eth0 | awk '{ print $4 }') way=$(ip route | awk '/^default/ { print $3 }')
ip addr flush dev eth0
ip link add br0 type bridge; ip tuntap add tap0 mode tap
for each in eth0 tap0; do ip link set $each master br0; done
for each in br0 tap0; do ip link set $each up; done
card=52:54:00$(od -An -N3 -tx1 /dev/urandom | tr ' ' :)
mkdir /seed; cd /seed
# With another name than the machine that the disk is from, it makes new keys for ssh.
echo "instance-id: $HOSTNAME" >meta-data
printf '#cloud-config\ndisable_root: false\nssh_pwauth: true\nssh_authorized_keys: ["%s"]\n' "$(cat /k/key.pub)" >user-data
cat >network-config <<END
version: 2
ethernets:
  one: {match: {macaddress: "$card"}, addresses: [$address], gateway4: $way, nameservers: {addresses: [1.1.1.1, 8.8.8.8]}}
END
genisoimage -quiet -output /seed.iso -volid cidata -joliet -rock user-data meta-data network-config
# What it says while it starts is in /started.
exec qemu-system-x86_64 -enable-kvm -cpu host -smp 2 -m 2048 -display none -monitor none -serial file:/started \
  -drive file="$disk",if=virtio,cache=unsafe -drive file=/seed.iso,if=virtio,format=raw,readonly=on \
  -netdev tap,id=net,ifname=tap0,script=no,downscript=no -device virtio-net-pci,netdev=net,mac="$card" -device virtio-rng-pci
