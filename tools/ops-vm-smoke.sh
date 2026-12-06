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
CONSOLE_LOG="$WORK/console.log"
if [ -n "${OPS_VM_RESULT_DIR:-}" ]; then
  mkdir -p "$OPS_VM_RESULT_DIR"
  # Write boot evidence continuously, so cancellation need not run a shell trap
  # before the following if:always artifact step can retain the diagnostics.
  CONSOLE_LOG="$OPS_VM_RESULT_DIR/guest-boot.log"
fi
cleanup() {
  if [ -n "$VM_PID" ]; then kill "$VM_PID" 2>/dev/null || true; wait "$VM_PID" 2>/dev/null || true; fi
  if [ -n "${OPS_VM_RESULT_DIR:-}" ]; then
    mkdir -p "$OPS_VM_RESULT_DIR"
    [ ! -f "$WORK/report.json" ] || cp "$WORK/report.json" "$OPS_VM_RESULT_DIR/report.json"
    [ ! -f "$WORK/panel-sanitized.log" ] || cp "$WORK/panel-sanitized.log" "$OPS_VM_RESULT_DIR/panel-sanitized.log"
    # Only public boot diagnostics are retained. Guest userdata, keys, passwords,
    # SQLite/vault data, raw application responses and process env are excluded.
    [ ! -f "$WORK/readiness-ssh.log" ] || cp "$WORK/readiness-ssh.log" "$OPS_VM_RESULT_DIR/readiness-ssh.log"
    [ ! -f "$WORK/cloud-init-status.log" ] || cp "$WORK/cloud-init-status.log" "$OPS_VM_RESULT_DIR/cloud-init-status.log"
    [ ! -f "$WORK/cloud-init-output.log" ] || cp "$WORK/cloud-init-output.log" "$OPS_VM_RESULT_DIR/cloud-init-output.log"
  fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
export OPS_VM_WORKDIR="$WORK" OPS_VM_FIREWALL="$MANAGER" OPS_VM_SCENARIO="$SCENARIO"
export OPS_VM_SERVER_BINARY="${OPS_VM_SERVER_BINARY:-$REPO/src-tauri/target/debug/leepanel-server}"
test -x "$OPS_VM_SERVER_BINARY"
download_image() {
  timeout --signal=TERM --kill-after=5s 600s curl --fail --location --retry 2 \
    --retry-max-time 540 --max-time 540 "$1" -o "$2"
}
download_checksums() {
  timeout --signal=TERM --kill-after=5s 90s curl --fail --location --retry 2 \
    --retry-max-time 60 --max-time 60 "$1" -o "$2"
}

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
            'tar', 'iproute2', 'nginx', 'ca-certificates', 'nftables', 'iptables', manager]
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
  echo 'Downloading official Ubuntu image (10-minute transfer deadline)'
  download_image "$BASE/$IMAGE" "$WORK/$IMAGE"
  download_checksums "$BASE/SHA256SUMS" "$WORK/checksums"
  (cd "$WORK"; awk -v image="$IMAGE" '$2==image || $2=="*"image {print $1"  "image}' checksums | sha256sum --check --strict -)
else
  IMAGE=debian-12-genericcloud-amd64.qcow2
  BASE=https://cloud.debian.org/images/cloud/bookworm/latest
  echo 'Downloading official Debian image (10-minute transfer deadline)'
  download_image "$BASE/$IMAGE" "$WORK/$IMAGE"
  download_checksums "$BASE/SHA512SUMS" "$WORK/checksums"
  (cd "$WORK"; awk -v image="$IMAGE" '$2==image || $2=="./"image || $2=="*"image {print $1"  "image}' checksums | sha512sum --check --strict -)
fi
qemu-img create -q -f qcow2 -F qcow2 -b "$WORK/$IMAGE" "$WORK/guest.qcow2" 18G
cloud-localds "$WORK/seed.iso" "$WORK/user-data" "$WORK/meta-data"
ACCEL=(-accel tcg -cpu max)
if [ -r /dev/kvm ] && [ -w /dev/kvm ]; then ACCEL=(-enable-kvm -cpu host); fi
qemu-system-x86_64 "${ACCEL[@]}" -machine q35 -m 3072 -smp 2 -display none \
  -serial "file:$CONSOLE_LOG" -monitor none \
  -drive "file=$WORK/guest.qcow2,if=virtio,format=qcow2" \
  -drive "file=$WORK/seed.iso,if=virtio,format=raw,readonly=on" \
  -netdev user,id=net0,hostfwd=tcp:127.0.0.1:2222-:22 -device virtio-net-pci,netdev=net0 &
VM_PID=$!
echo 'Disposable guest started; waiting for SSH and cloud-init prerequisites'
SSH=(timeout --signal=TERM --kill-after=1s 5s ssh -i "$WORK/client-key" -p 2222 -o BatchMode=yes -o ConnectTimeout=2
     -o StrictHostKeyChecking=yes -o "UserKnownHostsFile=$WORK/known_hosts" fixture-control@127.0.0.1)
READY=0
READINESS_DEADLINE=$((SECONDS + 720))
NEXT_DIAGNOSTIC=$((SECONDS + 60))
while [ "$SECONDS" -lt "$READINESS_DEADLINE" ]; do
  if "${SSH[@]}" 'test -f /var/lib/ops-fixture-ready' > "$WORK/readiness-ssh.log" 2>&1; then
    STATUS_RC=0
    "${SSH[@]}" 'sudo -n cloud-init status --long' > "$WORK/cloud-init-status.log" 2>&1 || STATUS_RC=$?
    # Ubuntu 24.04 may return 2 for a completed run with recoverable module
    # warnings. The fixture marker is touched by the final runcmd only after
    # all required users, packages, services and the SSH listener succeeded.
    if grep -Eq '^status:[[:space:]]+done' "$WORK/cloud-init-status.log"; then
      READY=1; break
    fi
    if [ "$STATUS_RC" -ne 0 ] && ! grep -Eq '^status:[[:space:]]+running' "$WORK/cloud-init-status.log"; then
      echo 'Cloud-init did not reach a verifiable done or running state' >&2
      cat "$WORK/cloud-init-status.log" >&2
      exit 1
    fi
  else
    SSH_STATUS=$?
  fi
  kill -0 "$VM_PID" 2>/dev/null || { echo 'Disposable VM exited unexpectedly' >&2; exit 1; }
  if [ "$SECONDS" -ge "$NEXT_DIAGNOSTIC" ]; then
    printf 'Guest process is alive; SSH readiness exit=%s (1=marker absent, 124=deadline, 255=transport/auth)\n' "$SSH_STATUS"
    # SSH diagnostic messages contain only this fixture's loopback address,
    # generated public host fingerprint, and failure class; no command secrets.
    tail -n 3 "$WORK/readiness-ssh.log"
    echo 'Latest public guest boot diagnostics:'
    tail -n 12 "$CONSOLE_LOG"
    if [ "$SSH_STATUS" = 1 ]; then
      "${SSH[@]}" 'sudo -n cloud-init status --long' || true
    fi
    NEXT_DIAGNOSTIC=$((SECONDS + 60))
  fi
  sleep 5
done
if [ "$READY" != 1 ]; then
  echo 'Disposable VM cloud-init did not finish' >&2
  "${SSH[@]}" 'sudo -n cloud-init status --long' > "$WORK/cloud-init-status.log" 2>&1 || true
  "${SSH[@]}" 'sudo -n cat /var/log/cloud-init-output.log' > "$WORK/cloud-init-output.log" 2>&1 || true
  cat "$WORK/cloud-init-status.log" >&2
  tail -n 80 "$WORK/cloud-init-output.log" >&2
  exit 1
fi
# Prevent background distribution maintenance changing a freshly approved hash.
"${SSH[@]}" 'sudo -n systemctl stop apt-daily.service apt-daily-upgrade.service 2>/dev/null || true'
echo "Running isolated $OS / $MANAGER / $SCENARIO acceptance"
python3 "$REPO/tools/ops_vm_smoke.py"
