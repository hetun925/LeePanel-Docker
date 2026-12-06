//! Fixed, reviewable remote operation adapters. No caller-supplied shell is accepted.
//! All modifying commands use a fresh identity-bound SSH session and sudo -n only.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use crate::WebContext;
use super::mcp;

const DOCKER_KEY: &str = "9DC858229FC7DD38854AE2D88D81803C0EBFCD88";
const MAX_TEXT: usize = 48 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Prepared {
    pub parameters: Value,
    pub precheck: Value,
    pub steps: Vec<String>,
    pub impact: String,
    pub privileged: bool,
    pub estimated_seconds: u64,
    pub rollback: String,
    pub risk: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunResult {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub rollback_status: String,
    pub uncertain: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Package { name: String, version: String }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Packages { packages: Vec<Package> }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Service { unit: String }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FirewallRule { manager: String, port: u16, protocol: String, source_cidr: String }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FirewallEnable { manager: String }

fn q(value: &str) -> String { format!("'{}'", value.replace('\'', "'\\''")) }
fn shell(script: &str, privileged: bool) -> String {
    let cmd = format!("/bin/bash -o pipefail -c {}", q(&format!("export LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin;\n{script}")));
    if privileged { format!("if [ \"$(id -u)\" = 0 ]; then {cmd}; else sudo -n -- {cmd}; fi") } else { cmd }
}
fn hash(value: &str) -> String { format!("{:x}", Sha256::digest(value.as_bytes())) }
fn bounded(value: &str) -> String {
    let redacted = mcp::redact_text(value);
    if redacted.len() <= MAX_TEXT { return redacted; }
    let mut end = MAX_TEXT;
    while !redacted.is_char_boundary(end) { end -= 1; }
    format!("{}\n[output truncated]", &redacted[..end])
}
fn decode<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T, String> {
    serde_json::from_value(value.clone()).map_err(|_| "Invalid or unknown operation parameters".into())
}
fn s<'a>(value: &'a Value, key: &str) -> &'a str { value.get(key).and_then(Value::as_str).unwrap_or("") }
fn b(value: &Value, key: &str) -> bool { value.get(key).and_then(Value::as_bool).unwrap_or(false) }
fn valid_package(name: &str) -> bool {
    (2..=100).contains(&name.len()) && name.as_bytes()[0].is_ascii_lowercase()
        && name.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"+.-".contains(&c))
}
fn valid_version(version: &str) -> bool {
    !version.is_empty() && version.len() <= 128 && version.as_bytes()[0].is_ascii_digit()
        && version.bytes().all(|c| c.is_ascii_alphanumeric() || b".+:~_-".contains(&c))
}
fn sensitive_package(name: &str) -> bool {
    ["docker", "containerd", "runc", "podman", "openssh", "ssh", "ufw", "firewall", "iptables", "nftables", "systemd", "linux-", "grub", "sudo", "passwd", "login", "libc6", "apt", "dpkg", "network", "netplan", "ifupdown", "dbus", "polkit", "init"].iter().any(|prefix| name == *prefix || name.starts_with(&format!("{prefix}-")) || name.starts_with(&format!("{prefix}.")) || prefix.ends_with('-') && name.starts_with(prefix))
}
fn normalize_cidr(value: &str) -> Result<String, String> {
    let (ip, prefix) = value.split_once('/').ok_or("sourceCidr must include a network prefix")?;
    let ip: IpAddr = ip.parse().map_err(|_| "Invalid source CIDR")?;
    let prefix: u8 = prefix.parse().map_err(|_| "Invalid source CIDR prefix")?;
    match ip {
        IpAddr::V4(ip) if prefix <= 32 => {
            let mask = if prefix == 0 { 0 } else { u32::MAX << (32-prefix) };
            Ok(format!("{}/{}", std::net::Ipv4Addr::from(u32::from(ip) & mask), prefix))
        },
        IpAddr::V6(ip) if prefix <= 128 => {
            let mask = if prefix == 0 { 0 } else { u128::MAX << (128-prefix) };
            Ok(format!("{}/{}", std::net::Ipv6Addr::from(u128::from(ip) & mask), prefix))
        },
        _ => Err("Invalid source CIDR prefix".into()),
    }
}
pub(crate) fn normalize_parameters(operation: &str, value: &Value) -> Result<Value, String> {
    match operation {
        "package.install" => {
            let mut p: Packages = decode(value)?;
            if p.packages.is_empty() || p.packages.len() > 20 { return Err("Choose 1–20 exact package versions".into()); }
            let mut seen = BTreeSet::new();
            for package in &p.packages {
                if !valid_package(&package.name) || sensitive_package(&package.name) || !valid_version(&package.version) || !seen.insert(package.name.clone()) {
                    return Err("Invalid, duplicate, or protected package; Docker/system/network changes require their own adapter".into());
                }
            }
            p.packages.sort_by(|a,b| a.name.cmp(&b.name));
            Ok(json!({"packages":p.packages}))
        },
        "package.refresh" | "docker.install" => { let _: Empty = decode(value)?; Ok(json!({})) },
        "service.restart" | "service.reload" => {
            let p: Service = decode(value)?;
            // Closed set: arbitrary systemd units may execute arbitrary privileged programs.
            let unit = if p.unit.ends_with(".service") { p.unit } else { format!("{}.service", p.unit) };
            if !matches!(unit.as_str(), "nginx.service" | "apache2.service" | "cron.service" | "rsyslog.service") {
                return Err("Service is not in the first-release maintenance allowlist (nginx, apache2, cron, rsyslog); critical/custom units are blocked".into());
            }
            Ok(json!({"unit":unit}))
        },
        "firewall.rule.add" => {
            let p: FirewallRule = decode(value)?;
            if !matches!(p.manager.as_str(),"ufw"|"firewalld") || p.port == 0 || !matches!(p.protocol.as_str(),"tcp"|"udp") { return Err("Invalid firewall manager, port or protocol".into()); }
            Ok(json!({"manager":p.manager,"port":p.port,"protocol":p.protocol,"sourceCidr":normalize_cidr(&p.source_cidr)?}))
        },
        "firewall.enable" => {
            let p: FirewallEnable = decode(value)?;
            if !matches!(p.manager.as_str(),"ufw"|"firewalld") { return Err("Unsupported firewall manager".into()); }
            Ok(json!({"manager":p.manager}))
        },
        _ => Err("Operation is not registered".into()),
    }
}

// Values are base64 records, never sourced/eval'd. Duplicate keys fail closed.
const PROBE: &str = r#"
set -eu
emit() { printf '%s=' "$1"; printf '%s' "$2" | base64 -w0; printf '\n'; }
os_field() { sed -n "s/^$1=//p" /etc/os-release | head -n1 | sed 's/^"//;s/"$//' ; }
priv() { if [ "$(id -u)" = 0 ]; then "$@"; else sudo -n -- "$@"; fi; }
emit id "$(os_field ID)"
emit version "$(os_field VERSION_ID)"
emit codename "$(os_field VERSION_CODENAME)"
emit arch "$(dpkg --print-architecture 2>/dev/null || uname -m)"
emit user "$(id -un)"
emit uid "$(id -u)"
fnos=0
if grep -Eiq 'fnos|feiniu|trim' /etc/os-release || [ -e /etc/fnos-release ] || [ -e /etc/trim_version ] || [ -d /usr/trim ]; then fnos=1; fi
emit fnos "$fnos"
root=0
if [ "$(id -u)" = 0 ] || sudo -n -- /bin/bash -c 'test "$(id -u)" = 0' >/dev/null 2>&1; then root=1; fi
emit root "$root"
sm=0; [ ! -d /run/systemd/system ] || { systemctl show -p Version --value >/dev/null 2>&1 && sm=1; }
emit systemd "$sm"
apt=0; command -v apt-get >/dev/null 2>&1 && command -v apt-cache >/dev/null 2>&1 && apt=1
emit apt "$apt"
for cmd in curl gpg fuser flock timeout sha256sum tar ss systemd-run; do
  if command -v "$cmd" >/dev/null 2>&1; then emit "has_$cmd" 1; else emit "has_$cmd" 0; fi
done
emit free "$(df -Pk /var | awk 'NR==2 {printf "%.0f",$4*1024}')"
busy=unknown
if command -v fuser >/dev/null 2>&1 && [ "$root" = 1 ]; then
  busy=0
  for file in /var/lib/dpkg/lock /var/lib/dpkg/lock-frontend /var/lib/apt/lists/lock /var/cache/apt/archives/lock; do
    [ ! -e "$file" ] || { if priv fuser "$file" >/dev/null 2>&1; then busy=1; fi; }
  done
fi
emit busy "$busy"
emit dpkgAudit "$(dpkg --audit 2>/dev/null || true)"
emit dpkgHash "$(sha256sum /var/lib/dpkg/status 2>/dev/null | cut -d' ' -f1)"
emit sourceHash "$(find /etc/apt -maxdepth 2 -type f -exec sha256sum {} \; 2>/dev/null | sort | sha256sum | cut -d' ' -f1)"
emit aptUnsafe "$(apt-config dump 2>/dev/null | grep -Ei '(AllowUnauthenticated|AllowInsecureRepositories|AllowDowngradeToInsecureRepositories).*\"(true|1)\"' || true)"
docker=0; command -v docker >/dev/null 2>&1 && docker=1
emit docker "$docker"
emit dockerVersion "$(docker --version 2>/dev/null || true)"
emit composeVersion "$(docker compose version --short 2>/dev/null || true)"
emit dockerConflicts "$(dpkg-query -W -f='${binary:Package} ${db:Status-Abbrev}\n' docker.io docker-ce docker-ce-cli containerd containerd.io runc podman-docker docker-compose docker-compose-v2 2>/dev/null | awk '$2 ~ /^ii/ {print $1}' || true)"
installed=''; active=''; summary=''
if command -v ufw >/dev/null 2>&1; then installed="ufw"; out=$(priv ufw status verbose 2>&1 || true); summary="$out"; if printf '%s' "$out" | grep -q '^Status: active'; then active='ufw'; fi; fi
if command -v firewall-cmd >/dev/null 2>&1; then installed="$installed firewalld"; if priv firewall-cmd --state >/dev/null 2>&1; then active="$active firewalld"; summary="$summary
$(priv firewall-cmd --list-all-zones 2>&1 || true)"; fi; fi
emit managers "$installed"
emit active "$active"
emit firewallSummary "$summary"
emit nftSummary "$(priv nft -s list ruleset 2>/dev/null | head -c 8192 || true)"
emit nftHash "$(priv nft -s list ruleset 2>/dev/null | sha256sum | cut -d' ' -f1)"
emit iptablesSummary "$(priv iptables -S 2>/dev/null | head -c 8192 || true)"
set -- ${SSH_CONNECTION:-}
emit sshPort "${4:-}"
emit sshClient "${1:-}"
emit sshListen "$(priv ss -H -ltnp 2>/dev/null | awk '/sshd/ {n=split($4,a,":"); print a[n]}' | sort -un || true)"
emit sshConfig "$(priv /usr/sbin/sshd -T 2>/dev/null | grep -E '^(port|listenaddress) ' || true)"
emit firewallHash "$(priv find /etc/ufw /etc/firewalld -type f -exec sha256sum {} \; 2>/dev/null | sort | sha256sum | cut -d' ' -f1)"
emit done 1
"#;

fn parse_probe(output: &str) -> Result<BTreeMap<String,String>,String> {
    use base64::Engine;
    let mut map = BTreeMap::new();
    for line in output.lines() {
        let (key, value) = line.split_once('=').ok_or("Malformed capability response")?;
        if key.is_empty() || !key.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c,b'_'|b'-')) { return Err("Malformed capability key".into()); }
        let decoded = base64::engine::general_purpose::STANDARD.decode(value).map_err(|_| "Malformed capability value")?;
        let decoded = String::from_utf8(decoded).map_err(|_| "Capability response must be UTF-8")?;
        if map.insert(key.to_string(),decoded).is_some() { return Err("Duplicate capability key".into()); }
    }
    if map.get("done").map(String::as_str)!=Some("1") { return Err("Incomplete capability detection".into()); }
    Ok(map)
}
fn detected(map: &BTreeMap<String,String>, key:&str) -> String { map.get(key).cloned().unwrap_or_default() }
fn supported_os(id:&str,version:&str,arch:&str) -> bool {
    // Extend this list only with a matching disposable-VM acceptance run.
    // The panel image itself remains available for amd64 and arm64 hosts.
    matches!((id,version),("ubuntu","24.04")|("debian","12")) && arch == "amd64"
}
async fn probe(ctx:&WebContext,server_id:&str,identity:Option<&Value>) -> Result<Value,String> {
    let command = shell(PROBE,false);
    let (out,err,code) = if let Some(identity)=identity { mcp::ops_remote_exec_bound(ctx,server_id,&command,45,identity).await? } else { mcp::ops_remote_exec(ctx,server_id,&command,45).await? };
    if code!=0 { return Err(format!("Read-only capability detection failed: {}",bounded(&err))); }
    let m=parse_probe(&out)?;
    let get=|key|detected(&m,key);
    let is_fnos=get("fnos")=="1";
    let id=get("id"); let version=get("version"); let arch=get("arch");
    let uid=get("uid").parse::<u32>().map_err(|_|"Invalid remote uid")?;
    let root=get("root")=="1";
    let apt=get("apt")=="1";
    let systemd=get("systemd")=="1";
    let ssh_port=get("sshPort").parse::<u16>().ok().filter(|v|*v>0);
    let listen:Vec<u16>=get("sshListen").lines().filter_map(|x|x.parse().ok()).collect();
    let managers:Vec<String>=get("managers").split_whitespace().map(str::to_owned).collect();
    let active:Vec<String>=get("active").split_whitespace().map(str::to_owned).collect();
    let mut blocked=Vec::new();
    if is_fnos { blocked.push("fnOS is managed by its vendor; all management writes are blocked".to_string()); }
    if !supported_os(&id,&version,&arch) { blocked.push("Unverified distribution/version/architecture; writes are blocked".to_string()); }
    if !root { blocked.push("Remote account needs non-interactive sudo -n for the fixed adapter; no password fallback".to_string()); }
    let mut supported=Vec::new();
    if blocked.is_empty() {
        if apt && get("has_fuser")=="1" && get("has_flock")=="1" && get("has_timeout")=="1" {
            supported.extend(["package.install","package.refresh"]);
            if systemd && get("docker")=="0" && get("dockerConflicts").is_empty() && get("has_curl")=="1" && get("has_gpg")=="1" { supported.push("docker.install"); }
        }
        if systemd { supported.extend(["service.restart","service.reload"]); }
        if systemd && managers.len()==1 && get("has_flock")=="1" && get("has_tar")=="1" && ssh_port.is_some_and(|port|listen.contains(&port)) && get("docker")=="0" {
            supported.extend(["firewall.rule.add","firewall.enable"]);
        }
    }
    Ok(json!({"serverId":server_id,"system":{"id":id,"version":version,"codename":get("codename"),"architecture":arch},
        "username":get("user"),"uid":uid,"sudoNonInteractive":root,"systemd":systemd,"packageManager":if apt {Some("apt")} else {None},
        "dockerInstalled":get("docker")=="1","dockerVersion":get("dockerVersion"),"composeVersion":get("composeVersion"),"dockerConflicts":get("dockerConflicts"),
        "firewall":{"managers":managers,"activeManagers":active,"summary":bounded(&get("firewallSummary")),"nftables":bounded(&get("nftSummary")),"nftablesHash":get("nftHash"),"iptables":bounded(&get("iptablesSummary"))},
        "sshPort":ssh_port,"sshListenPorts":listen,"sshClient":get("sshClient"),"sshConfig":get("sshConfig"),"freeDiskBytes":get("free").parse::<u64>().unwrap_or(0),
        "aptBusy":get("busy")!="0","aptAudit":get("dpkgAudit"),"aptUnsafe":get("aptUnsafe"),"dpkgHash":get("dpkgHash"),"sourceHash":get("sourceHash"),"firewallHash":get("firewallHash"),
        "isFnos":is_fnos,"supportedOperations":supported,"blockedReasons":blocked,"verification":"detected-not-live-validated"}))
}

pub async fn capabilities(ctx:&WebContext,server_id:&str)->Result<Value,String> { probe(ctx,server_id,None).await }

fn stable_environment(cap:&Value,operation:&str)->Value {
    let mut stable=json!({"system":cap["system"],"uid":cap["uid"],"username":cap["username"],"systemd":cap["systemd"],"sshPort":cap["sshPort"],"sshListenPorts":cap["sshListenPorts"],"isFnos":cap["isFnos"],"sudoNonInteractive":cap["sudoNonInteractive"]});
    if operation.starts_with("package.") || operation=="docker.install" {
        stable["dpkgHash"]=cap["dpkgHash"].clone(); stable["sourceHash"]=cap["sourceHash"].clone(); stable["dockerVersion"]=cap["dockerVersion"].clone();
    }
    if operation.starts_with("firewall.") {
        stable["firewall"]=cap["firewall"].clone(); stable["firewallHash"]=cap["firewallHash"].clone(); stable["sshConfig"]=cap["sshConfig"].clone(); stable["sshClient"]=cap["sshClient"].clone();
    }
    stable
}
fn require_operation(cap:&Value, operation:&str)->Result<(),String> {
    if b(cap,"isFnos") { return Err("fnOS is vendor-managed; this release blocks all ops writes, including Docker replacement".into()); }
    if !cap["supportedOperations"].as_array().is_some_and(|ops|ops.iter().any(|op|op==operation)) {
        return Err(format!("Operation is unavailable for this detected environment: {}",cap["blockedReasons"]));
    }
    if operation.starts_with("package.") || operation=="docker.install" {
        if b(cap,"aptBusy") { return Err("APT/dpkg lock is busy or could not be checked; wait and create a new plan".into()); }
        if !s(cap,"aptAudit").is_empty() { return Err("dpkg reports interrupted/unconfigured packages; manual recovery is required before planning".into()); }
        if !s(cap,"aptUnsafe").is_empty() { return Err("APT insecure repository settings are enabled; refusing an unverified installation".into()); }
        let minimum=if operation=="docker.install" { 2*1024*1024*1024_u64 } else { 512*1024*1024_u64 };
        if cap["freeDiskBytes"].as_u64().unwrap_or(0)<minimum { return Err("Insufficient free /var space (512 MiB minimum; Docker requires 2 GiB)".into()); }
    }
    Ok(())
}
fn packages_argv(parameters:&Value)->String {
    parameters["packages"].as_array().unwrap().iter().map(|p|q(&format!("{}={}",s(p,"name"),s(p,"version")))).collect::<Vec<_>>().join(" ")
}
fn apt_simulation(args:&str)->String {
    format!("apt-get -s --no-remove --no-install-recommends -o Debug::NoLocking=1 install {args}")
}
fn validate_simulation(output:&str, allow_docker:bool)->Result<(),String> {
    if output.contains("Remv ") || output.contains("WARNING: The following essential packages will be removed") || output.contains("downgraded") {
        return Err("Installation would remove or downgrade packages; this operation is blocked".into());
    }
    for line in output.lines().filter(|line|line.starts_with("Inst ")) {
        let name=line.split_whitespace().nth(1).unwrap_or("").split(':').next().unwrap_or("");
        if sensitive_package(name) && !(allow_docker && matches!(name,"docker-ce"|"docker-ce-cli"|"containerd.io"|"docker-buildx-plugin"|"docker-compose-plugin")) {
            return Err(format!("Dependency plan changes protected package {name}; use separate reviewed maintenance"));
        }
    }
    Ok(())
}
fn simulation_packages(output:&str)->Result<Vec<Package>,String> {
    let mut packages=BTreeMap::new();
    for line in output.lines().filter(|line|line.starts_with("Inst ")) {
        let name=line.split_whitespace().nth(1).ok_or("Malformed APT simulation")?;
        let name=name.split(':').next().unwrap_or("");
        let version=line.split_once('(').and_then(|(_,s)|s.split_whitespace().next()).ok_or("Malformed APT candidate")?;
        if !valid_package(name) || !valid_version(version) || packages.insert(name.to_string(),version.to_string()).is_some() {
            return Err("Malformed or duplicate dependency candidate".into());
        }
    }
    Ok(packages.into_iter().map(|(name,version)|Package{name,version}).collect())
}
fn frozen_args(requested:Vec<Package>,precheck:&Value)->Result<String,String> {
    let mut all:BTreeMap<String,String>=requested.into_iter().map(|p|(p.name,p.version)).collect();
    let dependencies:Vec<Package>=serde_json::from_value(precheck["dependencies"].clone()).map_err(|_|"Missing approved dependency versions")?;
    for p in dependencies {
        if !valid_package(&p.name) || !valid_version(&p.version) { return Err("Invalid approved dependency".into()); }
        if all.get(&p.name).is_some_and(|v|v!=&p.version) {return Err("Conflicting approved package versions".into());}
        all.insert(p.name,p.version);
    }
    Ok(all.into_iter().map(|(name,version)|q(&format!("{name}={version}"))).collect::<Vec<_>>().join(" "))
}
const SOURCE_SAFETY: &str = r#"
APT_TRUE='(yes|true|1|on|enable|enabled|with)'
APT_SOURCE_KEYS='(trusted|allow-insecure|allow-weak|allow-downgrade-to-insecure)'
if grep -REiq "(^|[[:space:]]|\[)${APT_SOURCE_KEYS}[[:space:]]*=[[:space:]]*['\"]?${APT_TRUE}(['\"]|[[:space:]]|\]|$)|^[[:space:]]*${APT_SOURCE_KEYS}[[:space:]]*:[[:space:]]*['\"]?${APT_TRUE}(['\"]|[[:space:]]|$)" /etc/apt/sources.list /etc/apt/sources.list.d 2>/dev/null; then
  echo 'Unverified APT source configuration is blocked' >&2
  exit 65
fi
APT_CONFIG=$(apt-config dump) || {
  echo 'Cannot inspect APT security configuration' >&2
  exit 65
}
if printf '%s\n' "$APT_CONFIG" | grep -Ei "(AllowUnauthenticated|AllowInsecureRepositories|AllowWeakRepositories|AllowDowngradeToInsecureRepositories).*\"${APT_TRUE}\"" >/dev/null; then
  echo 'Insecure APT security configuration is blocked' >&2
  exit 65
fi
"#;
fn docker_precheck_script(cap:&Value)->Result<String,String> {
    let id=s(&cap["system"],"id"); let code=s(&cap["system"],"codename"); let arch=s(&cap["system"],"architecture");
    if !code.bytes().all(|c|c.is_ascii_lowercase()) || code.is_empty() || !matches!(id,"ubuntu"|"debian") || !matches!(arch,"amd64"|"arm64") { return Err("Unrecognized Docker repository target".into()); }
    Ok(format!(r#"set -Eeuo pipefail
trap 'printf "Docker repository precheck failed at fixed step %s\\n" "$LINENO" >&2' ERR
{SOURCE_SAFETY}
test ! -e /etc/apt/sources.list.d/leepanel-docker.sources
test ! -e /etc/apt/keyrings/leepanel-docker.gpg
if grep -Rl 'download.docker.com' /etc/apt/sources.list /etc/apt/sources.list.d 2>/dev/null | grep -q .; then echo 'Existing Docker source must be reviewed manually' >&2; exit 65; fi
TMP=$(mktemp -d /tmp/leepanel-ops-check.XXXXXXXX)
trap 'rm -rf -- "$TMP"' EXIT
chmod 700 "$TMP"
mkdir "$TMP/gnupg" "$TMP/lists" "$TMP/sources" "$TMP/cache"
chmod 700 "$TMP/gnupg"
export GNUPGHOME="$TMP/gnupg"
BASE=https://download.docker.com/linux/{id}
curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location --max-time 30 "$BASE/gpg" -o "$TMP/key.asc"
gpg --batch --show-keys --with-colons "$TMP/key.asc" > "$TMP/key-metadata"
FP=$(awk -F: '$1=="fpr" && !found {{print $10;found=1}}' "$TMP/key-metadata")
test "$FP" = {DOCKER_KEY} || {{ echo 'Docker signing fingerprint mismatch' >&2; exit 65; }}
gpg --batch --yes --dearmor -o "$TMP/key.gpg" "$TMP/key.asc"
curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location --max-time 30 "$BASE/dists/{code}/InRelease" -o "$TMP/InRelease"
gpgv --keyring "$TMP/key.gpg" "$TMP/InRelease" >/dev/null 2>&1 || {{ echo 'Docker repository signature verification failed' >&2; exit 65; }}
REL=stable/binary-{arch}/Packages.gz
EXPECTED=$(awk -v path="$REL" '/^SHA256:/ {{insha=1;next}} /^[A-Z][A-Za-z0-9-]*:/ {{insha=0}} insha && $3==path {{print $1;exit}}' "$TMP/InRelease")
test "${{#EXPECTED}}" = 64
curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location --max-time 60 "$BASE/dists/{code}/$REL" -o "$TMP/Packages.gz"
printf '%s  %s\n' "$EXPECTED" "$TMP/Packages.gz" | sha256sum -c - >/dev/null
for f in /var/lib/apt/lists/*; do [ ! -f "$f" ] || ln -s "$f" "$TMP/lists/$(basename "$f")"; done
gzip -dc "$TMP/Packages.gz" > "$TMP/lists/download.docker.com_linux_{id}_dists_{code}_stable_binary-{arch}_Packages"
for f in /etc/apt/sources.list.d/*; do [ ! -f "$f" ] || ln -s "$f" "$TMP/sources/$(basename "$f")"; done
printf 'deb [arch={arch} signed-by=%s] %s {code} stable\n' "$TMP/key.gpg" "$BASE" > "$TMP/sources/leepanel-docker.list"
OPTS=(-o "Dir::State::lists=$TMP/lists" -o "Dir::Etc::sourceparts=$TMP/sources" -o "Dir::Cache=$TMP/cache" -o Debug::NoLocking=1)
ARGS=()
for P in docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin; do
  V=$(apt-cache "${{OPTS[@]}}" policy "$P" | awk '/Candidate:/ && !found {{print $2;found=1}}')
  test -n "$V" && test "$V" != '(none)' || {{ printf 'No verified Docker APT candidate for %s\\n' "$P" >&2; exit 65; }}
  printf 'PACKAGE|%s|%s\n' "$P" "$V"
  ARGS+=("$P=$V")
done
printf 'REPOSITORY|%s|{code}|{arch}|%s\n' "$BASE" "$EXPECTED"
apt-get "${{OPTS[@]}}" -s --no-remove --no-install-recommends install "${{ARGS[@]}}"
"#))
}

async fn prepare_bound(ctx:&WebContext,server_id:&str,operation:&str,parameters:&Value,identity:&Value)->Result<Prepared,String> {
    let parameters=normalize_parameters(operation,parameters)?;
    let cap=probe(ctx,server_id,Some(identity)).await?;
    require_operation(&cap,operation)?;
    let mut precheck=json!({"identity":identity,"environment":stable_environment(&cap,operation)});
    let mut steps=Vec::new();
    let (impact,rollback,risk,seconds)=match operation {
        "package.install" => {
            let args=packages_argv(&parameters);
            let query=format!("set -eu\n{SOURCE_SAFETY}\n{}\nprintf '\\nPACKAGE_POLICY\\n'\napt-cache policy {}",apt_simulation(&args),parameters["packages"].as_array().unwrap().iter().map(|p|q(s(p,"name"))).collect::<Vec<_>>().join(" "));
            let (out,err,code)=mcp::ops_remote_exec_bound(ctx,server_id,&shell(&query,false),60,identity).await?;
            if code!=0 { return Err(format!("Package/version precheck failed: {}",bounded(&err))); }
            validate_simulation(&out,false)?;
            precheck["packagePlan"]=json!(bounded(&out)); precheck["packagePlanHash"]=json!(hash(&out));
            precheck["dependencies"]=json!(simulation_packages(&out)?);
            steps.push(format!("apt-get --no-remove --no-install-recommends install {args}"));
            steps.push("Check dpkg status and the exact approved package versions".into());
            ("Installs the exact approved packages and displayed dependencies; package scripts may start services. Partial changes are possible on failure.","No automatic package rollback; preserve actual dpkg state for manual recovery","medium",900)
        },
        "package.refresh" => {
            let (out,err,code)=mcp::ops_remote_exec_bound(ctx,server_id,&shell(&format!("set -eu\n{SOURCE_SAFETY}\napt-cache policy"),false),30,identity).await?;
            if code!=0 { return Err(format!("Repository precheck failed: {}",bounded(&err))); }
            precheck["sources"]=json!(bounded(&out)); precheck["sourcesHash"]=json!(hash(&out));
            steps.push("apt-get -o APT::Update::Error-Mode=any update (existing sources only)".into());
            ("Refreshes signed package indexes only; does not upgrade packages or add software sources.","Index cache may be partially refreshed on network failure; no package rollback is claimed","medium",300)
        },
        "docker.install" => {
            if b(&cap,"dockerInstalled") || !s(&cap,"dockerConflicts").is_empty() { return Err("Docker/container runtime already exists; replacement and automatic removal are prohibited".into()); }
            let query=docker_precheck_script(&cap)?;
            let (out,err,code)=mcp::ops_remote_exec_bound(ctx,server_id,&shell(&query,false),150,identity).await?;
            if code!=0 { return Err(format!("Signed Docker repository precheck failed: {}",bounded(&err))); }
            validate_simulation(&out,true)?;
            let packages=parse_docker_packages(&out)?;
            precheck["dockerPackages"]=json!(packages);
            precheck["dependencies"]=json!(simulation_packages(&out)?);
            precheck["packagePlan"]=json!(bounded(&out));precheck["packagePlanHash"]=json!(hash(&out));
            steps.push(format!("Verify Docker release signing fingerprint {DOCKER_KEY}; add a dedicated signed-by official {} stable source",s(&cap["system"],"id")));
            steps.push("Refresh signed indexes and install the exact docker-ce, docker-ce-cli, containerd.io, docker-buildx-plugin and docker-compose-plugin versions shown in the precheck".into());
            steps.push("Verify Docker Engine API and Docker Compose; do not add users to groups or run containers".into());
            ("Adds Docker's signed package source, installs Engine/Compose and starts vendor package services. Docker may add firewall chains. Existing container installations and fnOS are blocked.","No automatic uninstall; failed installation may leave the approved source and partially configured packages","medium",1200)
        },
        "service.restart"|"service.reload" => {
            let unit=s(&parameters,"unit");
            let cmd=format!("set -eu\nsystemctl show --no-pager --property=LoadState,ActiveState,SubState,FragmentPath,CanReload {}\nsystemctl cat {} | sha256sum",q(unit),q(unit));
            let (out,err,code)=mcp::ops_remote_exec_bound(ctx,server_id,&shell(&cmd,false),30,identity).await?;
            if code!=0 || !out.contains("LoadState=loaded") { return Err(format!("Service is not loaded: {}",bounded(&err))); }
            if operation=="service.reload" && !out.contains("CanReload=yes") { return Err("This service does not support reload".into()); }
            precheck["serviceState"]=json!(out);
            let action=operation.strip_prefix("service.").unwrap(); steps.push(format!("systemctl {action} {}",q(unit)));steps.push("Verify ActiveState and return journal diagnostics on failure".into());
            ("The selected noncritical service may briefly interrupt its clients. No enable/disable/stop action is performed.","No automatic restart rollback; inspect service status and journal on failure","medium",120)
        },
        "firewall.rule.add"|"firewall.enable" => {
            firewall_guard(&cap,&parameters,operation)?;
            let manager=s(&parameters,"manager");
            let check=firewall_precheck_script(manager);
            let (out,err,code)=mcp::ops_remote_exec_bound(ctx,server_id,&shell(&check,true),45,identity).await?;
            if code!=0 { return Err(format!("Firewall rollback prerequisites are not met: {}",bounded(&err))); }
            precheck["firewallPrecheck"]=json!(out);
            steps.extend(["Create root-only rule/configuration backup and persistent systemd rollback timer; verify both before any firewall modification".into(),format!("Retain actual SSH listener port {} from the current client, then apply the approved {manager} change",cap["sshPort"]),"Open a separate identity-verified SSH connection and run a probe; cancel the rollback timer only after success".into()]);
            ("Changes the selected firewall's allowed traffic; existing policies are displayed in the precheck. No flush, rule deletion or default-policy change is permitted.","Persistent systemd timer restores original configuration and original active state after 3 minutes unless the separate SSH probe succeeds","high",180)
        },
        _=>return Err("Operation is not registered".into()),
    };
    Ok(Prepared { parameters,precheck,steps,impact:impact.into(),privileged:true,estimated_seconds:seconds,rollback:rollback.into(),risk:risk.into() })
}
pub async fn prepare(ctx:&WebContext,server_id:&str,operation:&str,parameters:&Value)->Result<Prepared,String> {
    let identity=mcp::ops_identity(ctx,server_id)?;
    prepare_bound(ctx,server_id,operation,parameters,&identity).await
}
fn parse_docker_packages(output:&str)->Result<Vec<Package>,String> {
    let expected=["docker-ce","docker-ce-cli","containerd.io","docker-buildx-plugin","docker-compose-plugin"];
    let packages:Vec<Package>=output.lines().filter_map(|line|line.strip_prefix("PACKAGE|")).map(|line| {
        let (name,version)=line.split_once('|').ok_or("Malformed Docker candidate")?;
        if !expected.contains(&name) || !valid_version(version) {return Err("Invalid Docker candidate");}
        Ok(Package{name:name.into(),version:version.into()})
    }).collect::<Result<_,_>>()?;
    if packages.len()!=5 || packages.iter().map(|p|&p.name).collect::<BTreeSet<_>>().len()!=5 {return Err("Missing or duplicate Docker candidates".into());}
    Ok(packages)
}

fn firewall_guard(cap:&Value,parameters:&Value,operation:&str)->Result<(),String> {
    let manager=s(parameters,"manager");
    let managers=cap["firewall"]["managers"].as_array().ok_or("Unknown firewall managers")?;
    if managers.len()!=1 || managers[0]!=manager { return Err("Firewall managers are ambiguous; exactly one installed manager is required".into()); }
    let port=cap["sshPort"].as_u64().filter(|p|*p>0 && *p<=65535).ok_or("Actual SSH listener port is unknown")?;
    if !cap["sshListenPorts"].as_array().is_some_and(|ports|ports.iter().any(|p|p.as_u64()==Some(port))) { return Err("Current SSH connection port is not confirmed by an sshd listener".into()); }
    if s(cap,"sshClient").parse::<IpAddr>().is_err() { return Err("Current SSH client address is unknown".into()); }
    if b(cap,"dockerInstalled") || !s(cap,"dockerConflicts").is_empty() { return Err("Docker/container firewall integration requires separate verification; firewall changes are blocked".into()); }
    let active=cap["firewall"]["activeManagers"].as_array().ok_or("Unknown firewall active state")?;
    if active.iter().any(|m|m!=manager) { return Err("Another firewall manager is active".into()); }
    if active.is_empty() {
        let iptables=s(&cap["firewall"],"iptables");
        if !s(&cap["firewall"],"nftables").trim().is_empty() || iptables.lines().any(|line| !matches!(line.trim(),"-P INPUT ACCEPT"|"-P FORWARD ACCEPT"|"-P OUTPUT ACCEPT"|"")) {
            return Err("Unmanaged firewall rules exist while the selected manager is inactive; refusing a lossy rollback".into());
        }
    }
    if operation=="firewall.rule.add" && !active.iter().any(|m|m==manager) { return Err("Add-rule requires an already active firewall; use a separately approved enable plan first".into()); }
    Ok(())
}
fn firewall_precheck_script(manager:&str)->String {
    let config=if manager=="ufw" {"/etc/ufw"} else {"/etc/firewalld"};
    let detail=if manager=="ufw" {
        r#"ufw status verbose
ufw show added
grep -E '^(DEFAULT_INPUT_POLICY|DEFAULT_OUTPUT_POLICY|DEFAULT_FORWARD_POLICY|IPV6)=' /etc/default/ufw
# Include boot policy and service listeners in the human-reviewed snapshot.
ss -H -lntu
# Preserve existing iptables/nft rules owned by other managers by refusing them.
if systemctl is-active --quiet nftables; then echo 'Independent nftables manager is active' >&2; exit 65; fi
for save in iptables-save ip6tables-save; do
  command -v "$save" >/dev/null
  "$save" | awk '
    /^\*/ && $0!="*filter" && $0!="*nat" {if (errors++ < 5) print "Unmanaged iptables table: " $0 > "/dev/stderr"; bad=1}
    /^:/ && $1 !~ /^:(INPUT|FORWARD|OUTPUT|PREROUTING|POSTROUTING|ufw-|ufw6-)/ {if (errors++ < 5) print "Unmanaged iptables chain: " $0 > "/dev/stderr"; bad=1}
    /^-A / && $2 !~ /^(ufw-|ufw6-)/ && $0 !~ /-j (ufw|ufw6)-/ {if (errors++ < 5) print "Unmanaged iptables rule: " $0 > "/dev/stderr"; bad=1}
    END {exit bad}' || { echo 'Unmanaged iptables rules prevent a reliable UFW restore' >&2; exit 65; }
done
"#
    } else {
        r#"if firewall-cmd --state >/dev/null 2>&1; then
  RUNTIME=$(firewall-cmd --list-all-zones | sed 's/ (active)//;s/[[:space:]]*$//')
  PERMANENT=$(firewall-cmd --permanent --list-all-zones | sed 's/ (active)//;s/[[:space:]]*$//')
  test "$RUNTIME" = "$PERMANENT" || { echo 'Runtime and permanent firewalld rules differ; refusing a lossy rollback' >&2; exit 65; }
  POLICIES=$(firewall-cmd --list-all-policies | sed 's/ (active)//;s/[[:space:]]*$//')
  SAVED_POLICIES=$(firewall-cmd --permanent --list-all-policies | sed 's/ (active)//;s/[[:space:]]*$//')
  test "$POLICIES" = "$SAVED_POLICIES" || { echo 'Runtime and permanent firewalld policies differ; refusing a lossy rollback' >&2; exit 65; }
  for scope in '' '--permanent'; do
    test -z "$(firewall-cmd $scope --get-ipsets)" || { echo 'IP sets require a separately verified rollback adapter' >&2; exit 65; }
    for query in --get-all-rules --get-all-chains --get-all-passthroughs; do
      test -z "$(firewall-cmd $scope --direct "$query")" || { echo 'Direct firewalld rules require separate rollback verification' >&2; exit 65; }
    done
  done
  nft -s list tables | awk '/^table / && !(($2=="inet" || $2=="ip" || $2=="ip6") && $3=="firewalld") {bad=1} END {exit bad}' || { echo 'Independent nftables tables prevent a reliable firewalld restore' >&2; exit 65; }
  for save in iptables-save ip6tables-save; do
    command -v "$save" >/dev/null
    "$save" | awk '/^-A / {bad=1} /^:/ && $1 !~ /^:(INPUT|FORWARD|OUTPUT|PREROUTING|POSTROUTING)$/ {bad=1} END {exit bad}' || { echo 'Legacy or independent iptables rules prevent a reliable firewalld restore' >&2; exit 65; }
  done
  firewall-cmd --get-default-zone
  firewall-cmd --get-active-zones
  printf '%s\n' "$RUNTIME"
  printf '%s\n' "$POLICIES"
else
  firewall-offline-cmd --get-default-zone
  firewall-offline-cmd --list-all-zones
  firewall-offline-cmd --list-all-policies
fi
ss -H -lntu
if systemctl is-active --quiet nftables; then echo 'Independent nftables manager is active' >&2; exit 65; fi
"#
    };
    format!(r#"set -eu
test -d /run/systemd/system
test -d {config} && test ! -L {config}
test "$(stat -c %u {config})" = 0
command -v flock >/dev/null
command -v tar >/dev/null
command -v sha256sum >/dev/null
systemctl show timers.target -p LoadState --value | grep -qx loaded
BOOT=$(systemctl is-enabled {manager} 2>/dev/null || true)
case "$BOOT" in enabled|disabled) ;; *) echo 'Unknown firewall boot state' >&2; exit 65;; esac
printf 'BOOT|%s\n' "$BOOT"
{detail}
"#)
}
fn firewall_scripts(parameters:&Value,precheck:&Value,job:&str)->Result<(String,String,String),String> {
    if job.len()!=32 || !job.bytes().all(|c|c.is_ascii_hexdigit()) {return Err("Invalid internal rollback identifier".into());}
    let manager=s(parameters,"manager");
    let environment=&precheck["environment"];
    let ssh_port=environment["sshPort"].as_u64().filter(|v|*v>0 && *v<=65535).ok_or("Unknown SSH port")?;
    let client=s(environment,"sshClient"); client.parse::<IpAddr>().map_err(|_|"Unknown SSH client address")?;
    let active=environment["firewall"]["activeManagers"].as_array().ok_or("Unknown firewall state")?.iter().any(|m|m==manager);
    let config=if manager=="ufw" {"ufw"} else {"firewalld"};
    let unit=format!("leepanel-rollback-{job}");
    let path=format!("/var/lib/leepanel-ops/{job}");
    let state=if active {"active"} else {"inactive"};
    let restore=if manager=="ufw" {
        if active { "ufw --force enable\nufw reload" } else {"ufw --force disable"}
    } else if active {"systemctl start firewalld\nfirewall-cmd --reload"} else {"systemctl stop firewalld"};
    let rollback=format!(r#"#!/bin/bash
set -eu
export LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin
JOB={path}
exec 9>"$JOB/decision.lock"
flock -x 9
[ ! -e "$JOB/committed" ] || exit 0
cd "$JOB"
sha256sum -c backup.sha256
mkdir -p "$JOB/restore"
tar -xpf config.tar -C "$JOB/restore"
# The backup was made from this exact fixed configuration directory.
test -d "$JOB/restore/etc/{config}"
if [ ! -e "$JOB/original-moved" ]; then
  mv /etc/{config} "$JOB/changed-config"
  mv "$JOB/restore/etc/{config}" /etc/{config}
  touch "$JOB/original-moved"
fi
{restore}
BOOT=$(cat "$JOB/boot-state")
case "$BOOT" in enabled) systemctl enable {manager} >/dev/null;; disabled) systemctl disable {manager} >/dev/null;; *) exit 65;; esac
printf 'rolled_back\n' > "$JOB/result"
systemctl disable {unit}.timer >/dev/null
"#);
    let action=if manager=="ufw" {
        let add=if parameters.get("port").is_some() {format!("ufw allow from {} to any port {} proto {}",q(s(parameters,"sourceCidr")),parameters["port"],q(s(parameters,"protocol")))} else {"ufw --force enable\nsystemctl enable ufw".into()};
        format!("ufw allow from {} to any port {ssh_port} proto tcp\n{add}",q(client))
    } else {
        let family=if client.contains(':') {"ipv6"} else {"ipv4"};
        let ssh_rule=format!("rule family=\"{family}\" source address=\"{client}\" port port=\"{ssh_port}\" protocol=\"tcp\" accept");
        let rule=if parameters.get("port").is_some() {
            let source=s(parameters,"sourceCidr");let family=if source.contains(':'){"ipv6"}else{"ipv4"};
            let rich=format!("rule family=\"{family}\" source address=\"{source}\" port port=\"{}\" protocol=\"{}\" accept",parameters["port"],s(parameters,"protocol"));
            format!("firewall-cmd --permanent --add-rich-rule={}\nfirewall-cmd --add-rich-rule={}",q(&rich),q(&rich))
        } else {"systemctl enable firewalld".into()};
        if active {format!("firewall-cmd --permanent --add-rich-rule={}\nfirewall-cmd --add-rich-rule={}\n{rule}",q(&ssh_rule),q(&ssh_rule))}
        else {format!("firewall-offline-cmd --add-rich-rule={}\nsystemctl start firewalld\n{rule}",q(&ssh_rule))}
    };
    let apply=format!(r#"set -eu
umask 077
install -d -m 700 -o root -g root /var/lib/leepanel-ops
test ! -e {path}
mkdir -m 700 {path}
JOB={path}
printf '%s\n' {state} > "$JOB/original-state"
systemctl is-enabled {manager} > "$JOB/boot-state" 2>/dev/null || test "$(cat "$JOB/boot-state")" = disabled
tar -cpf "$JOB/config.tar" -C / etc/{config}
(cd "$JOB" && sha256sum config.tar > backup.sha256 && sha256sum -c backup.sha256)
printf '%s' {rollback_literal} > "$JOB/rollback.sh"
chmod 700 "$JOB/rollback.sh"
bash -n "$JOB/rollback.sh"
DEADLINE=$(date -u -d '+180 seconds' '+%Y-%m-%d %H:%M:%S UTC')
printf '[Unit]\nDescription=LeePanel approved firewall rollback\n[Service]\nType=oneshot\nExecStart=/bin/bash {path}/rollback.sh\n' > /etc/systemd/system/{unit}.service
printf '[Unit]\nDescription=LeePanel firewall safety deadline\n[Timer]\nOnCalendar=%s\nPersistent=true\nAccuracySec=1s\nRandomizedDelaySec=0\nUnit={unit}.service\n[Install]\nWantedBy=timers.target\n' "$DEADLINE" > /etc/systemd/system/{unit}.timer
systemctl daemon-reload
systemctl enable --now {unit}.timer
systemctl is-active --quiet {unit}.timer
NEXT=$(systemctl show {unit}.timer -p NextElapseUSecRealtime --value)
test -n "$NEXT" && test "$NEXT" != n/a
systemctl show {unit}.service -p LoadState --value | grep -qx loaded
# No network policy has changed before this point.
exec 9>"$JOB/decision.lock"
flock -x 9
test ! -e "$JOB/result"
{action}
printf 'applied\n' > "$JOB/applied"
printf 'ROLLBACK_ARMED|{job}\n'
"#,rollback_literal=q(&rollback));
    let commit=format!(r#"set -eu
JOB={path}
exec 9>"$JOB/decision.lock"
flock -x 9
test -f "$JOB/applied"
test ! -e "$JOB/result"
systemctl is-active --quiet {unit}.timer
printf 'committed\n' > "$JOB/committed"
systemctl disable --now {unit}.timer
printf 'verified\n' > "$JOB/result"
printf 'FIREWALL_VERIFIED\n'
"#);
    let status=format!("if test -f {result}; then cat {result}; elif systemctl is-failed --quiet {unit}.service; then printf 'rollback_failed\\n'; else printf 'rollback_pending\\n'; fi",result=q(&format!("{path}/result")));
    Ok((apply,commit,status))
}
const WRITE_GUARD: &str = r#"
set -eu
umask 077
install -d -m 700 -o root -g root /run/leepanel-ops
exec 8>/run/leepanel-ops/operation.lock
flock -n 8 || { echo 'Another controlled operation is active' >&2; exit 75; }
# Apt takes its own fcntl locks atomically; never delete lock files or kill their owners.
"#;
fn install_script(operation:&str,parameters:&Value,precheck:&Value)->Result<(String,u64),String> {
    match operation {
        "package.install"=> {
            let requested:Packages=decode(parameters)?;
            let args=frozen_args(requested.packages,precheck)?;
            let mut verify=String::new();
            for p in parameters["packages"].as_array().unwrap() {
                verify.push_str(&format!("test \"$(dpkg-query -W -f='${{Status}}|${{Version}}' {})\" = {}\n",q(s(p,"name")),q(&format!("install ok installed|{}",s(p,"version")))));
            }
            Ok((format!("{WRITE_GUARD}\n{SOURCE_SAFETY}\nexport DEBIAN_FRONTEND=noninteractive\ntimeout --signal=TERM --kill-after=30s 900s apt-get -y --no-remove --no-install-recommends -o DPkg::Lock::Timeout=0 install {args}\n{verify}"),960))
        },
        "package.refresh"=>Ok((format!("{WRITE_GUARD}\n{SOURCE_SAFETY}\ntimeout --signal=TERM --kill-after=30s 300s apt-get -o APT::Update::Error-Mode=any -o DPkg::Lock::Timeout=0 update"),360)),
        "docker.install"=> {
            let system=&precheck["environment"]["system"];
            let id=s(system,"id");let codename=s(system,"codename");let arch=s(system,"architecture");
            if !matches!(id,"ubuntu"|"debian") || codename.is_empty() || !codename.bytes().all(|c|c.is_ascii_lowercase()) || !matches!(arch,"amd64"|"arm64") {return Err("Invalid Docker target".into());}
            let packages:Vec<Package>=serde_json::from_value(precheck["dockerPackages"].clone()).map_err(|_|"Missing frozen Docker versions")?;
            if packages.len()!=5 || packages.iter().any(|p|!valid_version(&p.version)||!matches!(p.name.as_str(),"docker-ce"|"docker-ce-cli"|"containerd.io"|"docker-buildx-plugin"|"docker-compose-plugin")) {return Err("Invalid frozen Docker versions".into());}
            let args=frozen_args(packages,precheck)?;
            Ok((format!(r#"{WRITE_GUARD}
{SOURCE_SAFETY}
command -v docker >/dev/null 2>&1 && {{ echo 'Docker appeared after approval; refusing replacement' >&2; exit 65; }}
test ! -e /etc/apt/sources.list.d/leepanel-docker.sources
test ! -e /etc/apt/keyrings/leepanel-docker.gpg
TMP=$(mktemp -d /tmp/leepanel-ops-install.XXXXXXXX)
trap 'rm -rf -- "$TMP"' EXIT
chmod 700 "$TMP"
mkdir "$TMP/gnupg"; chmod 700 "$TMP/gnupg"; export GNUPGHOME="$TMP/gnupg"
curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location --max-time 30 https://download.docker.com/linux/{id}/gpg -o "$TMP/key.asc"
gpg --batch --show-keys --with-colons "$TMP/key.asc" > "$TMP/key-metadata"
FP=$(awk -F: '$1=="fpr" && !found {{print $10;found=1}}' "$TMP/key-metadata")
test "$FP" = {DOCKER_KEY}
gpg --batch --yes --dearmor -o "$TMP/key.gpg" "$TMP/key.asc"
install -d -m 755 /etc/apt/keyrings
install -m 644 "$TMP/key.gpg" /etc/apt/keyrings/leepanel-docker.gpg
printf 'Types: deb\nURIs: https://download.docker.com/linux/{id}\nSuites: {codename}\nComponents: stable\nArchitectures: {arch}\nSigned-By: /etc/apt/keyrings/leepanel-docker.gpg\n' > /etc/apt/sources.list.d/leepanel-docker.sources
export DEBIAN_FRONTEND=noninteractive
timeout --signal=TERM --kill-after=30s 300s apt-get -o APT::Update::Error-Mode=any update
timeout --signal=TERM --kill-after=30s 900s apt-get -y --no-remove --no-install-recommends -o DPkg::Lock::Timeout=0 install {args}
systemctl is-active --quiet docker
docker version --format '{{{{.Server.Version}}}}'
docker compose version --short
"#),1260))
        },
        "service.restart"|"service.reload"=> {
            let action=operation.strip_prefix("service.").unwrap();let unit=q(s(parameters,"unit"));
            Ok((format!("{WRITE_GUARD}\ntimeout --signal=TERM --kill-after=10s 90s systemctl {action} {unit}\nsystemctl is-active --quiet {unit} || {{ systemctl status --no-pager {unit}; journalctl -u {unit} -n 30 --no-pager; exit 1; }}\nsystemctl show --no-pager -p ActiveState,SubState {unit}"),120))
        },
        _=>Err("No write script for operation".into()),
    }
}

pub async fn execute(ctx:&WebContext,server_id:&str,operation:&str,parameters:&Value,expected_precheck:&Value)->Result<RunResult,String> {
    let identity=expected_precheck.get("identity").ok_or("Plan is missing bound target identity")?;
    super::ops::report_progress(ctx,"Rechecking the approved target identity, permissions and environment before any changes")?;
    let fresh=prepare_bound(ctx,server_id,operation,parameters,identity).await?;
    if &fresh.precheck!=expected_precheck { return Err("Environment or package/service/firewall precheck changed; cancel this plan and request new approval".into()); }
    if operation.starts_with("firewall.") {
        super::ops::report_progress(ctx,"Backing up firewall configuration and arming a persistent rollback timer before applying the approved change")?;
        let job=uuid::Uuid::new_v4().simple().to_string();
        let (apply,commit,status)=firewall_scripts(&fresh.parameters,expected_precheck,&job)?;
        let applied=mcp::ops_remote_exec_bound(ctx,server_id,&shell(&format!("{WRITE_GUARD}\n{apply}"),true),90,identity).await;
        let (stdout,stderr,exit)=match applied {
            Ok((out,err,code))=>(out,err,Some(code)),
            Err(error)=>(String::new(),error,None),
        };
        if exit==Some(0) {
            super::ops::report_progress(ctx,"Firewall change applied; verifying a separate SSH connection before canceling rollback")?;
            // The transport helper deliberately creates an independent new SSH connection.
            let verify=mcp::ops_remote_exec_bound(ctx,server_id,&shell("printf 'LEEPANEL_SECOND_SSH_OK\\n'",false),30,identity).await;
            if let Ok((probe,_,0))=verify {
                if probe.trim()=="LEEPANEL_SECOND_SSH_OK" {
                    if let Ok((out,err,0))=mcp::ops_remote_exec_bound(ctx,server_id,&shell(&commit,true),30,identity).await {
                        return Ok(RunResult{success:true,exit_code:Some(0),stdout:bounded(&format!("{stdout}\n{out}")),stderr:bounded(&err),rollback_status:"not_required".into(),uncertain:false});
                    }
                }
            }
        }
        super::ops::report_rollback_pending(ctx)?;
        // Recovery itself is owned by the persistent systemd timer, never by
        // this loop. Losing this worker cannot prevent the remote rollback.
        let deadline=tokio::time::Instant::now()+std::time::Duration::from_secs(210);
        let mut rollback_status="rollback_pending";
        loop {
            if let Ok((out,_,0))=mcp::ops_remote_exec_bound(ctx,server_id,&shell(&status,true),15,identity).await {
                match out.trim() {
                    "rolled_back"=>{rollback_status="rolled_back";break;},
                    "rollback_failed"=>{rollback_status="rollback_failed";break;},
                    _=>{},
                }
            }
            if tokio::time::Instant::now()>=deadline {break;}
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        }
        let diagnostic=match rollback_status {
            "rolled_back"=>"Firewall verification failed; the autonomous timer restored the original configuration and boot state.",
            "rollback_failed"=>"Firewall verification failed and the autonomous rollback service failed. Inspect the server through its console; further writes remain blocked.",
            _=>"Firewall verification failed; recovery could not be verified. The autonomous timer owns recovery; inspect target state before further operations.",
        };
        return Ok(RunResult{success:false,exit_code:exit,stdout:bounded(&stdout),stderr:bounded(&format!("{stderr}\n{diagnostic}")),rollback_status:rollback_status.into(),uncertain:rollback_status!="rolled_back"});
    }
    let (script,timeout)=install_script(operation,&fresh.parameters,expected_precheck)?;
    super::ops::report_progress(ctx,&format!("Running approved {operation}; package operations cannot be safely canceled once started"))?;
    match mcp::ops_remote_exec_bound(ctx,server_id,&shell(&script,true),timeout,identity).await {
        Ok((out,err,code))=>Ok(RunResult {success:code==0,exit_code:Some(code),stdout:bounded(&out),stderr:bounded(&format!("{err}{}",if code==0 {""} else {"\nOperation failed; partial remote changes may remain. No automatic rollback was performed."})),rollback_status:"not_available".into(),uncertain:matches!(code,-1|124|137|143)}),
        Err(error)=>Ok(RunResult{success:false,exit_code:None,stdout:String::new(),stderr:bounded(&format!("{error}\nRemote completion is unknown; do not repeat this operation until its actual state is checked.")),rollback_status:"not_available".into(),uncertain:true}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schemas_reject_shell_unknown_fields_and_protected_changes() {
        for invalid in [json!({"command":"id"}),json!({"packages":[{"name":"jq;id","version":"1.0"}]}),json!({"packages":[{"name":"jq","version":"1.0","script":"id"}]}),json!({"packages":[{"name":"docker.io","version":"1.0"}]}),json!({"packages":[{"name":"openssh-server","version":"1.0"}]}),json!({"packages":[{"name":"jq","version":"$(id)"}]})] {
            assert!(normalize_parameters("package.install",&invalid).is_err());
        }
        for unit in ["sshd.service","networking","mysql.service","custom-root.service","-x","nginx;id"] { assert!(normalize_parameters("service.restart",&json!({"unit":unit})).is_err()); }
        assert!(normalize_parameters("package.refresh",&json!({"url":"https://evil"})).is_err());
        assert!(normalize_parameters("firewall.enable",&json!({"manager":"ufw","flush":true})).is_err());
        assert!(normalize_parameters("firewall.rule.add",&json!({"manager":"ufw","port":0,"protocol":"tcp","sourceCidr":"0.0.0.0/0"})).is_err());
        assert!(normalize_parameters("firewall.rule.add",&json!({"manager":"ufw","port":80,"protocol":"tcp;id","sourceCidr":"0.0.0.0/0"})).is_err());
        assert!(normalize_parameters("firewall.rule.add",&json!({"manager":"ufw","port":80,"protocol":"tcp","sourceCidr":"$(id)/0"})).is_err());
        assert_eq!(normalize_parameters("service.reload",&json!({"unit":"nginx"})).unwrap(),json!({"unit":"nginx.service"}));
    }
    #[test]
    fn normalized_parameters_and_networks_are_unambiguous() {
        let normalized=normalize_parameters("package.install",&json!({"packages":[{"name":"zstd","version":"1.0"},{"name":"jq","version":"1.7.1-3"}]})).unwrap();
        assert_eq!(normalized["packages"][0]["name"],"jq");
        assert_eq!(normalize_cidr("192.0.2.42/24").unwrap(),"192.0.2.0/24");
        assert_eq!(normalize_cidr("2001:db8::42/64").unwrap(),"2001:db8::/64");
        assert!(normalize_cidr("1.2.3.4/33").is_err());
        assert!(normalize_parameters("package.install",&json!({"packages":[{"name":"jq","version":"1.0"},{"name":"jq","version":"1.0"}]})).is_err());
    }
    #[test]
    fn fnos_unknown_os_locks_and_disk_fail_closed() {
        assert!(supported_os("debian","12","amd64"));
        assert!(supported_os("ubuntu","24.04","amd64"));
        for (id,version,arch) in [("fnos","12","amd64"),("ubuntu","20.04","amd64"),("ubuntu","22.04","amd64"),("ubuntu","24.04","arm64"),("linuxmint","24.04","amd64"),("debian","13","amd64"),("debian","12","mips")] {assert!(!supported_os(id,version,arch));}
        let mut c=json!({"isFnos":true,"supportedOperations":["docker.install"],"aptBusy":false,"freeDiskBytes":4000000000_u64});
        assert!(require_operation(&c,"docker.install").is_err());
        c["isFnos"]=json!(false);c["aptBusy"]=json!(true);
        assert!(require_operation(&c,"docker.install").is_err());
        c["aptBusy"]=json!(false);c["freeDiskBytes"]=json!(20);
        assert!(require_operation(&c,"docker.install").is_err());
    }
    #[test]
    fn simulation_cannot_hide_removals_or_critical_dependencies() {
        assert!(validate_simulation("Remv openssh-server [1.0]",false).is_err());
        assert!(validate_simulation("Inst systemd [1] (2 Debian:stable)",false).is_err());
        assert!(validate_simulation("Inst docker-ce (5:29.0.0 Ubuntu)",false).is_err());
        assert!(validate_simulation("Inst docker-ce (5:29.0.0 Ubuntu)",true).is_ok());
        let d=simulation_packages("Inst libjq1 (1.7.1-3 Debian:12/stable [amd64])\nInst jq (1.7.1-3 Debian:12/stable [amd64])").unwrap();
        assert_eq!(d.len(),2);assert_eq!(d[0].version,"1.7.1-3");
        assert!(simulation_packages("Inst jq (bad;evil Debian)").is_err());
    }
    #[test]
    fn capability_records_reject_truncation_duplicate_and_invalid_encoding() {
        assert!(parse_probe("uid=MA==\n").is_err());
        assert!(parse_probe("done=MQ==\ndone=MQ==\n").is_err());
        assert!(parse_probe("done=%%%\n").is_err());
        let parsed=parse_probe("uid=MA==\nhas_systemd-run=MQ==\ndone=MQ==\n").unwrap();
        assert_eq!(parsed["uid"],"0");
    }
    #[test]
    fn firewall_requires_actual_listener_and_a_single_manager() {
        let mut cap=json!({"firewall":{"managers":["ufw"],"activeManagers":["ufw"]},"sshPort":22,"sshListenPorts":[22],"sshClient":"192.0.2.1","dockerInstalled":false});
        let p=json!({"manager":"ufw"});
        assert!(firewall_guard(&cap,&p,"firewall.enable").is_ok());
        cap["sshListenPorts"]=json!([2222]);assert!(firewall_guard(&cap,&p,"firewall.enable").is_err());
        cap["sshListenPorts"]=json!([22]);cap["firewall"]["managers"]=json!(["ufw","firewalld"]);assert!(firewall_guard(&cap,&p,"firewall.enable").is_err());
        cap["firewall"]["managers"]=json!(["ufw"]);cap["dockerInstalled"]=json!(true);assert!(firewall_guard(&cap,&p,"firewall.enable").is_err());
    }

    #[cfg(unix)]
    fn run_source_safety(source: &str, apt_dump: &str, apt_fail: bool) -> std::process::Output {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("leepanel-source-safety-{}", uuid::Uuid::new_v4()));
        let source_dir = root.join("sources.list.d");
        let bin_dir = root.join("bin");
        std::fs::create_dir_all(&source_dir).unwrap();
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::write(root.join("sources.list"), source).unwrap();

        let apt_config = bin_dir.join("apt-config");
        std::fs::write(
            &apt_config,
            "#!/bin/sh\nif [ \"${FAKE_APT_FAIL:-0}\" = 1 ]; then exit 1; fi\nprintf '%s\\n' \"$FAKE_APT_DUMP\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&apt_config, std::fs::Permissions::from_mode(0o700)).unwrap();

        let script = format!("set -Eeuo pipefail\n{}", SOURCE_SAFETY.replace("/etc/apt", root.to_str().unwrap()));
        let path = format!("{}:{}", bin_dir.display(), std::env::var("PATH").unwrap_or_default());
        let output = std::process::Command::new("bash")
            .arg("-c")
            .arg(script)
            .env("PATH", path)
            .env("FAKE_APT_DUMP", apt_dump)
            .env("FAKE_APT_FAIL", if apt_fail { "1" } else { "0" })
            .output()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
        output
    }

    #[cfg(unix)]
    #[test]
    fn source_safety_rejects_all_boolean_true_forms_and_apt_probe_failure() {
        for source in [
            "Types: deb\nTrusted: true\n",
            "Types: deb\n  Trusted:\t\"TRUE\"\r\n",
            "deb [trusted=1] https://example.invalid stable main\n",
            "deb [allow-insecure=on] https://example.invalid stable main\n",
            "deb [allow-weak=enable] https://example.invalid stable main\n",
            "deb [allow-downgrade-to-insecure=enabled] https://example.invalid stable main\n",
        ] {
            assert!(!run_source_safety(source, "", false).status.success(), "source was accepted: {source}");
        }
        for apt_dump in [
            "APT::Get::AllowUnauthenticated \"true\";",
            "Acquire::AllowInsecureRepositories \"1\";",
            "Acquire::AllowWeakRepositories \"on\";",
            "Acquire::AllowDowngradeToInsecureRepositories \"enabled\";",
        ] {
            assert!(!run_source_safety("", apt_dump, false).status.success(), "APT setting was accepted: {apt_dump}");
        }

        for source in [
            "Types: deb\nURIs: https://example.invalid\nSuites: stable\nComponents: main\nTrusted: false\n",
            "deb [trusted=no signed-by=/etc/apt/keyrings/example.gpg] https://example.invalid stable main\n",
            "deb [allow-weak=0] https://example.invalid stable main\n",
        ] {
            assert!(run_source_safety(source, "APT::Get::AllowUnauthenticated \"false\";", false).status.success(), "safe source was rejected: {source}");
        }
        assert!(run_source_safety("", "Acquire::AllowInsecureRepositories \"truthy\";", false).status.success());
        assert!(!run_source_safety("", "", true).status.success());
    }

    #[cfg(unix)]
    #[test]
    fn generated_scripts_parse_as_bash_and_cannot_expand_literal_arguments() {
        let env=json!({"system":{"id":"debian","version":"12","codename":"bookworm","architecture":"amd64"},"sshPort":22,"sshClient":"192.0.2.1","firewall":{"activeManagers":["ufw"]}});
        let pre=json!({"environment":env,"dependencies":[],"dockerPackages":[{"name":"docker-ce","version":"5:29.0.0"},{"name":"docker-ce-cli","version":"5:29.0.0"},{"name":"containerd.io","version":"2.0.0"},{"name":"docker-buildx-plugin","version":"0.1.0"},{"name":"docker-compose-plugin","version":"2.1.0"}]});
        let mut scripts=vec![PROBE.to_string(),firewall_precheck_script("ufw"),firewall_precheck_script("firewalld"),docker_precheck_script(&json!({"system":pre["environment"]["system"]})).unwrap()];
        for operation in ["package.refresh","docker.install","service.restart"] {
            scripts.push(install_script(operation,&json!({"unit":"nginx.service"}),&pre).unwrap().0);
        }
        for manager in ["ufw","firewalld"] {
            let (apply,commit,status)=firewall_scripts(&json!({"manager":manager,"port":8080,"protocol":"tcp","sourceCidr":"192.0.2.0/24"}),&pre,"abcdef0123456789abcdef0123456789").unwrap();
            scripts.extend([apply,commit,status]);
        }
        for script in scripts {
            let mut child=std::process::Command::new("bash").arg("-n").stdin(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
            use std::io::Write;
            child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
            let out=child.wait_with_output().unwrap();assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
        }
        let literal="$(printf INJECTED) ' ; echo nope";
        let out=std::process::Command::new("bash").arg("-c").arg(shell(&format!("printf '%s' {}",q(literal)),false)).output().unwrap();
        assert!(out.status.success());assert_eq!(String::from_utf8(out.stdout).unwrap(),literal);
    }
}
