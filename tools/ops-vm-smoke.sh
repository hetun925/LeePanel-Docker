#!/usr/bin/env bash
# Runs ONLY against a newly created, loopback-forwarded QEMU guest. No server URL,
# external SSH host, user-supplied credential, or production volume is accepted.
set -euo pipefail
umask 077

OS=${1:?usage: ops-vm-smoke.sh ubuntu|debian ufw|firewalld normal|rollback|rollback-failure}
MANAGER=${2:?missing firewall manager}
SCENARIO=${3:-normal}
case "$OS/$MANAGER/$SCENARIO" in
  ubuntu/ufw/normal|debian/firewalld/normal|ubuntu/ufw/rollback|ubuntu/ufw/rollback-failure) ;;
  *) echo 'Unknown isolated acceptance matrix entry' >&2; exit 64 ;;
esac
REPO=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
WORK=$(mktemp -d "${RUNNER_TEMP:-/tmp}/leepanel-ops-vm.XXXXXXXX")
VM_PID=''
cleanup() {
  if [ -n "$VM_PID" ]; then kill "$VM_PID" 2>/dev/null || true; wait "$VM_PID" 2>/dev/null || true; fi
  if [ -n "${OPS_VM_RESULT_DIR:-}" ]; then
    mkdir -p "$OPS_VM_RESULT_DIR"
    [ ! -f "$WORK/report.json" ] || cp "$WORK/report.json" "$OPS_VM_RESULT_DIR/report.json"
    [ ! -f "$WORK/panel-sanitized.log" ] || cp "$WORK/panel-sanitized.log" "$OPS_VM_RESULT_DIR/panel-sanitized.log"
    # Only public boot diagnostics are retained. Guest userdata, keys, passwords,
    # SQLite/vault data, raw application responses and process env are excluded.
    [ ! -f "$WORK/console.log" ] || tail -n 150 "$WORK/console.log" > "$OPS_VM_RESULT_DIR/guest-boot.log"
  fi
}
trap cleanup EXIT INT TERM
export OPS_VM_WORKDIR="$WORK" OPS_VM_FIREWALL="$MANAGER" OPS_VM_SCENARIO="$SCENARIO"
export OPS_VM_SERVER_BINARY="${OPS_VM_SERVER_BINARY:-$REPO/src-tauri/target/debug/leepanel-server}"
test -x "$OPS_VM_SERVER_BINARY"

ssh-keygen -q -t ed25519 -N '' -f "$WORK/client-key"
ssh-keygen -q -t ed25519 -N '' -f "$WORK/host-key"
python3 - <<'PY'
import json, os, pathlib, secrets, subprocess
root = pathlib.Path(os.environ['OPS_VM_WORKDIR'])
password = secrets.token_urlsafe(32)
admin = secrets.token_urlsafe(32)
for value in [password, admin]:
    print('::add-mask::' + value, flush=True)
(root / 'ssh-password').write_text(password)
(root / 'admin-password').write_text(admin)
hashed = subprocess.run(['openssl', 'passwd', '-6', '-stdin'], input=password,
                        text=True, capture_output=True, check=True).stdout.strip()
public = (root / 'client-key.pub').read_text().strip()
host_public = (root / 'host-key.pub').read_text().strip()
(root / 'known_hosts').write_text('[127.0.0.1]:2222 ' + host_public + '\n')
manager = os.environ['OPS_VM_FIREWALL']
packages = ['sudo', 'curl', 'gnupg', 'gpgv', 'gzip', 'psmisc', 'util-linux', 'coreutils',
            'tar', 'iproute2', 'nginx', 'ca-certificates', manager]
cloud = {
    'hostname': 'leepanel-disposable-ops', 'manage_etc_hosts': True,
    'ssh_pwauth': True, 'disable_root': True,
    'ssh_keys': {'ed25519_private': (root / 'host-key').read_text(),
                 'ed25519_public': host_public},
    'users': [
        {'name': 'ops', 'shell': '/bin/bash', 'lock_passwd': False,
         'hashed_passwd': hashed, 'ssh_authorized_keys': [public], 'groups': []},
        {'name': 'fixture-control', 'shell': '/bin/bash', 'lock_passwd': True,
         'ssh_authorized_keys': [public], 'groups': []},
    ],
    'write_files': [
        {'path': '/etc/sudoers.d/90-ops-fixture', 'permissions': '0440',
         'content': 'ops ALL=(ALL) NOPASSWD: ALL\n'},
        {'path': '/etc/sudoers.d/91-control-fixture', 'permissions': '0440',
         'content': 'fixture-control ALL=(ALL) NOPASSWD: ALL\n'},
        {'path': '/etc/ssh/sshd_config.d/00-ops-fixture.conf', 'permissions': '0644',
         'content': 'PasswordAuthentication yes\nKbdInteractiveAuthentication no\nHostKey /etc/ssh/ssh_host_ed25519_key\n'},
    ],
    'package_update': True, 'package_upgrade': False, 'packages': packages,
    'runcmd': [
        ['systemctl', 'stop', 'apt-daily.timer', 'apt-daily-upgrade.timer'],
        ['systemctl', 'mask', 'apt-daily.service', 'apt-daily-upgrade.service'],
        ['systemctl', 'disable', '--now', manager],
        ['systemctl', 'enable', '--now', 'nginx'],
        ['systemctl', 'restart', 'ssh'],
        ['touch', '/var/lib/ops-fixture-ready'],
    ],
}
# JSON is valid YAML and prevents quoting errors in ephemeral credentials/keys.
(root / 'user-data').write_text('#cloud-config\n' + json.dumps(cloud))
(root / 'meta-data').write_text('instance-id: leepanel-ops-' + secrets.token_hex(10) + '\n')
(root / 'static').mkdir()
(root / 'static' / 'index.html').write_text('<!doctype html><title>Isolated API acceptance</title>')
PY

if [ "$OS" = ubuntu ]; then
  IMAGE=noble-server-cloudimg-amd64.img
  BASE=https://cloud-images.ubuntu.com/noble/current
  curl --fail --location --retry 3 --max-time 600 "$BASE/$IMAGE" -o "$WORK/$IMAGE"
  curl --fail --location --retry 3 --max-time 60 "$BASE/SHA256SUMS" -o "$WORK/checksums"
  (cd "$WORK"; awk -v image="$IMAGE" '$2==image || $2=="*"image {print $1"  "image}' checksums | sha256sum --check --strict -)
else
  IMAGE=debian-12-genericcloud-amd64.qcow2
  BASE=https://cloud.debian.org/images/cloud/bookworm/latest
  curl --fail --location --retry 3 --max-time 600 "$BASE/$IMAGE" -o "$WORK/$IMAGE"
  curl --fail --location --retry 3 --max-time 60 "$BASE/SHA512SUMS" -o "$WORK/checksums"
  (cd "$WORK"; awk -v image="$IMAGE" '$2==image || $2=="./"image || $2=="*"image {print $1"  "image}' checksums | sha512sum --check --strict -)
fi
qemu-img create -q -f qcow2 -F qcow2 -b "$WORK/$IMAGE" "$WORK/guest.qcow2" 18G
cloud-localds "$WORK/seed.iso" "$WORK/user-data" "$WORK/meta-data"
ACCEL=(-accel tcg -cpu max)
if [ -r /dev/kvm ] && [ -w /dev/kvm ]; then ACCEL=(-enable-kvm -cpu host); fi
qemu-system-x86_64 "${ACCEL[@]}" -machine q35 -m 3072 -smp 2 -display none \
  -serial "file:$WORK/console.log" -monitor none \
  -drive "file=$WORK/guest.qcow2,if=virtio,format=qcow2" \
  -drive "file=$WORK/seed.iso,if=virtio,format=raw,readonly=on" \
  -netdev user,id=net0,hostfwd=tcp:127.0.0.1:2222-:22 -device virtio-net-pci,netdev=net0 &
VM_PID=$!
SSH=(ssh -i "$WORK/client-key" -p 2222 -o BatchMode=yes -o ConnectTimeout=5
     -o StrictHostKeyChecking=yes -o "UserKnownHostsFile=$WORK/known_hosts" fixture-control@127.0.0.1)
READY=0
for _ in $(seq 1 180); do
  if "${SSH[@]}" 'test -f /var/lib/ops-fixture-ready && sudo -n cloud-init status --wait >/dev/null' >/dev/null 2>&1; then READY=1; break; fi
  kill -0 "$VM_PID" 2>/dev/null || { echo 'Disposable VM exited unexpectedly' >&2; exit 1; }
  sleep 5
done
if [ "$READY" != 1 ]; then echo 'Disposable VM cloud-init did not finish' >&2; exit 1; fi
# Prevent background distribution maintenance changing a freshly approved hash.
"${SSH[@]}" 'sudo -n systemctl stop apt-daily.service apt-daily-upgrade.service 2>/dev/null || true'
echo "Running isolated $OS / $MANAGER / $SCENARIO acceptance"
python3 "$REPO/tools/ops_vm_smoke.py"
