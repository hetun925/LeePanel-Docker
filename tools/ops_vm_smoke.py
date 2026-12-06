#!/usr/bin/env python3
"""Exercise public Web/MCP approval APIs against a disposable, owned Linux VM.

Never point this harness at an existing server. ops-vm-smoke.sh supplies the VM's
pre-generated host key, ephemeral credentials, and loopback-only forwarded port.
No production addresses or credentials are accepted by this program.
"""
import base64
import hashlib
import http.cookiejar
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
import time
import urllib.error
import urllib.request
import uuid


ROOT = Path(os.environ["OPS_VM_WORKDIR"]).resolve()
BASE = "http://127.0.0.1:18095"
SERVER_ID = "isolated-ops-vm"
TOOLS = ["ops_capabilities", "ops_plan", "ops_plan_status", "ops_cancel_plan"]
OPERATIONS = ["package.install", "package.refresh", "docker.install", "service.restart",
              "service.reload", "firewall.enable", "firewall.rule.add"]


class Acceptance:
    def __init__(self):
        self.password = (ROOT / "ssh-password").read_text().strip()
        self.admin_password = (ROOT / "admin-password").read_text().strip()
        self.token = ""
        self.token_id = ""
        self.jar = http.cookiejar.CookieJar()
        self.http = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(self.jar))
        self.mcp_http = urllib.request.build_opener()
        self.csrf = ""
        self.process = None
        self.logfile = None
        self.results = []
        self.scenario = os.environ.get("OPS_VM_SCENARIO", "normal")
        self.manager = os.environ["OPS_VM_FIREWALL"]

    def safe(self, value):
        text = str(value)
        for secret in [self.password, self.admin_password, self.token]:
            if secret:
                text = text.replace(secret, "[fixture credential redacted]")
        return text

    def record(self, name, **details):
        row = {"check": name, "passed": True, **details}
        self.results.append(row)
        print(json.dumps(row), flush=True)

    def request(self, path, payload=None, bearer=False, csrf=True):
        headers = {"Accept": "application/json", "Origin": BASE}
        if payload is not None:
            headers["Content-Type"] = "application/json"
        if bearer:
            headers["Authorization"] = "Bearer " + self.token
        elif csrf and self.csrf:
            headers["X-CSRF-Token"] = self.csrf
        body = None if payload is None else json.dumps(payload).encode()
        req = urllib.request.Request(BASE + path, body, headers)
        try:
            # The AI client never receives the Web administrator's cookie jar.
            opener = self.mcp_http if bearer else self.http
            with opener.open(req, timeout=360) as response:
                return response.status, json.load(response)
        except urllib.error.HTTPError as error:
            try:
                value = json.load(error)
            except (ValueError, UnicodeDecodeError):
                value = {"error": "non-JSON HTTP error"}
            return error.code, value

    def invoke(self, command, args=None, expect_error=False):
        code, response = self.request("/api/invoke", {"command": command, "args": args or {}})
        failed = code != 200 or not response.get("ok")
        if expect_error:
            assert failed, f"{command} unexpectedly succeeded"
            return response
        assert not failed, self.safe(f"{command} HTTP {code}: {response}")
        return response["data"]

    def rpc(self, method, params=None, expect_error=False):
        code, response = self.request("/api/mcp", {
            "jsonrpc": "2.0", "id": str(uuid.uuid4()), "method": method,
            "params": params or {},
        }, bearer=True, csrf=False)
        failed = code != 200 or "error" in response
        if not failed:
            failed = response.get("result", {}).get("isError", False)
        if expect_error:
            assert failed, f"{method} unexpectedly succeeded"
            return response
        assert not failed, self.safe(f"MCP {method} HTTP {code}: {response}")
        return response["result"]

    def tool(self, name, arguments, expect_error=False):
        result = self.rpc("tools/call", {"name": name, "arguments": arguments}, expect_error)
        if expect_error:
            return result
        content = result["content"]
        assert content and content[0]["type"] == "text"
        return json.loads(content[0]["text"])

    def ssh(self, script, check=True, timeout=120):
        # Only the harness-created loopback VM is reachable through this command.
        result = subprocess.run([
            "ssh", "-i", str(ROOT / "client-key"), "-p", "2222",
            "-o", "BatchMode=yes", "-o", "ConnectTimeout=10",
            "-o", "StrictHostKeyChecking=yes", "-o", f"UserKnownHostsFile={ROOT / 'known_hosts'}",
            "ops@127.0.0.1", script,
        ], capture_output=True, text=True, timeout=timeout)
        if check:
            assert result.returncode == 0, self.safe(f"VM fixture command failed: {result.stderr[-3000:]}")
        return result

    def start(self):
        env = dict(os.environ)
        env.update({"LEEPANEL_BIND": "127.0.0.1:18095", "LEEPANEL_COOKIE_SECURE": "false",
                    "LEEPANEL_DATA_DIR": str(ROOT / "panel-data"),
                    "LEEPANEL_ADMIN_PASSWORD_FILE": str(ROOT / "admin-password"),
                    "LEEPANEL_STATIC_DIR": str(ROOT / "static"), "RUST_LOG": "warn"})
        self.logfile = (ROOT / "panel.log").open("a", encoding="utf-8")
        self.process = subprocess.Popen([os.environ["OPS_VM_SERVER_BINARY"]], env=env,
                                        stdout=self.logfile, stderr=subprocess.STDOUT)
        for _ in range(60):
            if self.process.poll() is not None:
                raise AssertionError("Panel process exited during startup; inspect the sanitized job log")
            try:
                code, _ = self.request("/healthz", csrf=False)
                if code == 200:
                    break
            except (OSError, ValueError):
                pass
            time.sleep(1)
        else:
            raise AssertionError("Panel startup timed out")
        code, response = self.request("/api/auth/login", {"password": self.admin_password}, csrf=False)
        assert code == 200 and "csrfToken" in response, "Administrator login failed"
        self.csrf = response["csrfToken"]

    def stop(self):
        if self.process and self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=15)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait(timeout=10)
        if self.logfile:
            self.logfile.close()

    def configure(self):
        host_public = (ROOT / "host-key.pub").read_text().split()
        digest = hashlib.sha256(base64.b64decode(host_public[1])).digest()
        fingerprint = base64.b64encode(digest).decode().rstrip("=")
        self.invoke("known_hosts_add", {"host": "[127.0.0.1]:2222", "key_type": host_public[0],
                                         "fingerprint": "SHA256:" + fingerprint})
        self.invoke("config_save", {"connection": {
            "id": SERVER_ID, "name": "Disposable Linux acceptance VM", "host": "127.0.0.1",
            "port": 2222, "username": "ops", "auth_type": "password", "password": self.password,
            "remember_me": True, "auth_mode": "direct_root", "sudo_password_mode": "ask",
        }})
        token = self.invoke("ai_terminal_create_token", {"name": "Disposable acceptance client"})
        self.token_id, self.token = token["id"], token["token"]
        overview = self.invoke("ops_overview")
        self.invoke("ops_grants_set", {"expectedRevision": overview["grantsRevision"], "grants": [{
            "tokenId": self.token_id, "serverId": SERVER_ID, "tools": TOOLS,
            "operations": OPERATIONS, "riskCeiling": "high", "expiresAt": int(time.time()) + 7200,
            "allowPlan": True,
        }]})
        self.invoke("ops_set_enabled", {"enabled": True})
        self.rpc("initialize", {"protocolVersion": "2024-11-05", "capabilities": {},
                                "clientInfo": {"name": "disposable-linux-acceptance", "version": "1"}})
        found = {tool["name"] for tool in self.rpc("tools/list")["tools"]}
        assert set(TOOLS).issubset(found)
        assert not any("approve" in name or "execute" in name for name in found)
        code, _ = self.request("/api/invoke", {"command": "ops_plan_decide", "args": {}},
                               bearer=True, csrf=False)
        assert code in [401, 403], "An MCP bearer token authenticated a Web approval request"
        self.record("authenticated MCP discovery contains four planning tools and no approval tool")

    def plan(self, operation, parameters, expect_error=False):
        return self.tool("ops_plan", {"serverId": SERVER_ID, "operation": operation,
                                      "parameters": parameters, "requestId": str(uuid.uuid4())}, expect_error)

    def approve(self, plan):
        assert plan["status"] == "pending_approval"
        assert plan["serverId"] == SERVER_ID and plan["hash"]
        args = {"planId": plan["id"], "hash": plan["hash"], "approve": True,
                "confirmTarget": SERVER_ID}
        self.invoke("ops_plan_decide", {**args, "hash": "0" * 64}, expect_error=True)
        if plan["risk"] == "high":
            self.invoke("ops_plan_decide", {**args, "confirmTarget": "another-server"}, expect_error=True)
        self.invoke("ops_plan_decide", args)
        self.invoke("ops_plan_decide", args, expect_error=True)

    def wait(self, plan, timeout=1500, success=True):
        deadline = time.monotonic() + timeout
        last = None
        while time.monotonic() < deadline:
            result = self.tool("ops_plan_status", {"planId": plan["id"]})
            if result["status"] != last:
                print(f"{plan['operation']}: {result['status']}", flush=True)
                last = result["status"]
            if result["status"] not in ["pending_approval", "approved", "executing", "rollback_pending"]:
                if success:
                    assert result["status"] == "succeeded", self.safe(json.dumps(result))
                    assert result["exitCode"] == 0 and not result["uncertain"]
                return result
            time.sleep(3)
        raise AssertionError(f"{plan['operation']} did not finish before the acceptance deadline")

    def execute(self, operation, parameters, timeout=1500):
        plan = self.plan(operation, parameters)
        self.approve(plan)
        result = self.wait(plan, timeout)
        self.record(operation, planId=plan["id"], status=result["status"], exitCode=result["exitCode"])
        return result

    def normal(self):
        capabilities = self.tool("ops_capabilities", {"serverId": SERVER_ID})
        assert capabilities["sshPort"] == 22 and 22 in capabilities["sshListenPorts"]
        assert capabilities["sudoNonInteractive"] and capabilities["systemd"]
        assert capabilities["firewall"]["managers"] == [self.manager]
        self.record("actual guest SSH listener detection", listenerPort=22, forwardedPort=2222,
                    system=capabilities["system"])

        # Simulated fnOS marker verifies the conservative refusal, not actual fnOS compatibility.
        self.ssh("sudo -n touch /etc/fnos-release")
        try:
            fnos = self.tool("ops_capabilities", {"serverId": SERVER_ID})
            assert fnos["isFnos"] and not fnos["supportedOperations"]
            self.plan("docker.install", {}, expect_error=True)
        finally:
            self.ssh("sudo -n rm /etc/fnos-release")
        self.record("simulated fnOS marker refuses Docker installation and all operation writes",
                    actualFnosValidated=False)

        groups_before = self.ssh("id -Gn").stdout.strip()
        self.ssh("sudo -n mv /etc/sudoers.d/90-ops-fixture /root/90-ops-fixture")
        try:
            denied = self.tool("ops_capabilities", {"serverId": SERVER_ID})
            assert not denied["sudoNonInteractive"] and not denied["supportedOperations"]
            self.plan("package.refresh", {}, expect_error=True)
            assert self.ssh("id -Gn").stdout.strip() == groups_before
        finally:
            # A second fixture user has an independent key and sudo rule, used only to restore the test setup.
            self.control("sudo -n mv /root/90-ops-fixture /etc/sudoers.d/90-ops-fixture")
        self.record("no sudo-n refuses writes without changing remote user groups")

        self.plan("package.install", {"packages": [{"name": "jq;id", "version": "1"}]}, expect_error=True)
        self.tool("ops_plan_decide", {"planId": "unused", "approve": True}, expect_error=True)
        self.record("MCP cannot approve and shell injection is refused")
        self.execute("package.refresh", {})
        version = self.ssh("apt-cache policy jq | awk '/Candidate:/ {print $2;exit}'").stdout.strip()
        assert re.fullmatch(r"[A-Za-z0-9.+:~_-]+", version), "No signed jq candidate"
        self.execute("package.install", {"packages": [{"name": "jq", "version": version}]})
        installed = self.ssh("dpkg-query -W -f='${Version}' jq").stdout.strip()
        assert installed == version
        self.record("installed package has the exact approved version", package="jq", version=installed)
        self.execute("service.restart", {"unit": "nginx.service"})
        self.execute("service.reload", {"unit": "nginx.service"})
        self.execute("firewall.enable", {"manager": self.manager})
        firewall = self.execute("firewall.rule.add", {"manager": self.manager, "port": 18443,
                                                      "protocol": "tcp", "sourceCidr": "10.0.2.0/24"})
        assert "FIREWALL_VERIFIED" in firewall["stdout"]
        assert self.ssh("printf SECOND_CLIENT_CONNECTED").stdout == "SECOND_CLIENT_CONNECTED"
        if self.manager == "ufw":
            rules = self.ssh("sudo -n ufw status").stdout
        else:
            rules = self.ssh("sudo -n firewall-cmd --list-rich-rules").stdout
        assert "18443" in rules
        self.record("firewall rule exists and an independent SSH client reconnects")

        # A container engine may manage firewall chains. Finish the firewall checks first.
        self.execute("docker.install", {}, timeout=1800)
        docker = self.ssh("sudo -n docker version --format '{{.Server.Version}}'; docker compose version --short").stdout.strip().splitlines()
        assert len(docker) == 2 and all(docker)
        assert not self.ssh("sudo -n docker ps -aq").stdout.strip(), "Installer unexpectedly ran a container"
        assert self.ssh("id -Gn").stdout.strip() == groups_before
        self.plan("docker.install", {}, expect_error=True)
        self.record("Docker Engine and Compose installed once with no containers or group changes",
                    engineVersion=docker[0], composeVersion=docker[1])
        self.stop()
        self.start()
        restored = self.tool("ops_plan_status", {"planId": firewall["id"]})
        assert restored["status"] == "succeeded" and restored["hash"] == firewall["hash"]
        self.record("completed approval and execution history survives panel process restart")
        pending = self.plan("service.restart", {"unit": "nginx.service"})
        self.invoke("ops_set_enabled", {"enabled": False})
        stopped = self.invoke("ops_plan_get", {"planId": pending["id"]})
        assert stopped["status"] == "canceled"
        self.plan("service.restart", {"unit": "nginx.service"}, expect_error=True)
        self.invoke("ops_set_enabled", {"enabled": True})
        self.record("emergency stop invalidates an unexecuted plan and refuses further planning")
        pending = self.plan("service.restart", {"unit": "nginx.service"})
        self.invoke("ai_terminal_revoke_token", {"id": self.token_id})
        revoked = self.invoke("ops_plan_get", {"planId": pending["id"]})
        assert revoked["status"] == "canceled"
        self.tool("ops_plan_status", {"planId": pending["id"]}, expect_error=True)
        self.record("Token revocation invalidates the unused approval and rejects the MCP client")

    def control(self, script):
        result = subprocess.run([
            "ssh", "-i", str(ROOT / "client-key"), "-p", "2222", "-o", "BatchMode=yes",
            "-o", "ConnectTimeout=10", "-o", "StrictHostKeyChecking=yes",
            "-o", f"UserKnownHostsFile={ROOT / 'known_hosts'}", "fixture-control@127.0.0.1", script,
        ], text=True, capture_output=True, timeout=120)
        assert result.returncode == 0, self.safe(result.stderr[-2000:])
        return result

    def rollback(self):
        # This shell exists ONLY inside the ephemeral VM. Product code has no fault switch.
        wrapper = r'''#!/bin/bash
set -eu
if [ "${1:-}" = -c ] && [[ "${2:-}" == *LEEPANEL_SECOND_SSH_OK* ]]; then
  echo 'Deliberately failing separate SSH probe in isolated acceptance VM' >&2
  exit 79
fi
/bin/bash "$@"
rc=$?
if [ "${1:-}" = -c ] && [[ "${2:-}" == *ROLLBACK_ARMED* ]] && [ -e /tmp/ops-fixture-corrupt-rollback ]; then
  sudo -n /bin/bash -c 'set -eu; for file in /var/lib/leepanel-ops/*/config.tar; do cp "$file" "$file.fixture-original"; printf fixture-corruption > "$file"; done'
fi
exit "$rc"
'''
        encoded = base64.b64encode(wrapper.encode()).decode()
        self.control("printf %s " + shlex.quote(encoded) + " | base64 -d | sudo -n tee /usr/local/bin/ops-fixture-shell >/dev/null; "
                     "sudo -n chmod 755 /usr/local/bin/ops-fixture-shell; sudo -n usermod -s /usr/local/bin/ops-fixture-shell ops")
        if self.scenario == "rollback-failure":
            self.control("touch /tmp/ops-fixture-corrupt-rollback")
        plan = self.plan("firewall.enable", {"manager": self.manager})
        self.approve(plan)
        deadline = time.monotonic() + 120
        while time.monotonic() < deadline:
            result = self.tool("ops_plan_status", {"planId": plan["id"]})
            if result["status"] not in ["pending_approval", "approved", "executing"]:
                break
            time.sleep(3)
        assert result["status"] == "rollback_pending", self.safe(json.dumps(result))
        assert result["rollbackStatus"] == "rollback_pending"
        jobs = self.control("sudo -n find /var/lib/leepanel-ops -mindepth 1 -maxdepth 1 -type d").stdout.splitlines()
        assert len(jobs) == 1
        job = jobs[0]
        assert re.fullmatch(r"/var/lib/leepanel-ops/[a-f0-9]{32}", job)
        unit = "leepanel-rollback-" + job.rsplit("/", 1)[1]
        timer = self.control("sudo -n systemctl cat " + unit + ".timer").stdout
        assert "Persistent=true" in timer and "OnCalendar=" in timer
        assert self.control("sudo -n systemctl is-active " + unit + ".timer").stdout.strip() == "active"
        self.record("failed independent SSH verification leaves a persistent autonomous rollback timer armed")
        self.plan("package.refresh", {}, expect_error=True)
        self.record("pending autonomous rollback holds the lease and prevents another write plan")
        deadline = time.monotonic() + 240
        while time.monotonic() < deadline:
            state = self.control("sudo -n systemctl show " + unit + ".service -p Result --value").stdout.strip()
            if self.scenario == "rollback-failure":
                if state == "exit-code":
                    break
            else:
                done = self.control("sudo -n test -f " + job + "/result && sudo -n cat " + job + "/result || true").stdout.strip()
                if done == "rolled_back":
                    break
            time.sleep(3)
        else:
            raise AssertionError("The autonomous rollback service did not reach the expected outcome")
        result = self.wait(plan, timeout=45, success=False)
        if self.scenario == "rollback-failure":
            assert state == "exit-code"
            assert self.control("sudo -n test -e " + job + "/result; printf %s $?" ).stdout.strip() == "1"
            assert result["status"] == "failed" and result["uncertain"]
            assert result["rollbackStatus"] == "rollback_failed"
            self.record("corrupted backup is rejected and automatic rollback failure remains unresolved")
            self.plan("package.refresh", {}, expect_error=True)
            self.record("unknown outcome retains the execution lease and prevents automatic retry")
        else:
            assert "Status: inactive" in self.control("sudo -n ufw status").stdout
            assert self.control("sudo -n systemctl is-enabled ufw || true").stdout.strip() == "disabled"
            assert self.control("sudo -n stat -c '%U %a' " + job).stdout.strip() == "root 700"
            assert result["status"] == "rolled_back" and not result["uncertain"]
            assert result["rollbackStatus"] == "rolled_back"
            self.record("timer restores the original inactive firewall configuration and disabled boot state")
            recovery = self.plan("package.refresh", {})
            assert recovery["status"] == "pending_approval"
            self.tool("ops_cancel_plan", {"planId": recovery["id"]})
            self.record("verified rollback is persisted and a new operation still requires a new approval")

    def run(self):
        try:
            self.start()
            self.configure()
            if self.scenario == "normal":
                self.normal()
            else:
                self.rollback()
        except BaseException as error:
            self.results.append({"check": "acceptance", "passed": False, "error": self.safe(error)})
            raise
        finally:
            self.stop()
            report = {"scenario": self.scenario, "firewall": self.manager, "checks": self.results,
                      "actualFnosValidated": False, "officialAiClientsValidated": False}
            (ROOT / "report.json").write_text(self.safe(json.dumps(report, indent=2)), encoding="utf-8")
            log = ROOT / "panel.log"
            if log.exists():
                (ROOT / "panel-sanitized.log").write_text(
                    self.safe(log.read_text(encoding="utf-8", errors="replace")), encoding="utf-8")


if __name__ == "__main__":
    Acceptance().run()
