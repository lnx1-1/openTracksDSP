#![cfg_attr(not(feature = "desktop"), allow(dead_code))]
//! Program settings kept between runs (settings.json in the data folder): web port, network
//! access, API token, meter polling and REW's address. Command-line options override them.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_PORT: u16 = 8080;
/// name of the Windows firewall rule this program adds
#[cfg_attr(not(windows), allow(dead_code))] // the firewall buttons are Windows-only
pub const FIREWALL_RULE: &str = "openTracksDSP 4x4";
/// the rule's name before the program was renamed (removed together with the new one)
#[cfg_attr(not(windows), allow(dead_code))] // the firewall buttons are Windows-only
pub const FIREWALL_RULE_OLD: &str = "OpenDSP 4x4";

/// Write a file in the data folder safely: unchanged content is not written again (a Pi's SD
/// card wears with every write), and new content goes to a temporary file that is flushed and
/// then renamed over the old one, so a power cut leaves either the old or the new file, never half.
pub fn write_file(path: &Path, data: impl AsRef<[u8]>) -> std::io::Result<()> {
    use std::io::Write;
    let data = data.as_ref();
    if std::fs::read(path).map(|old| old == data).unwrap_or(false) {
        return Ok(());
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        // the token and the certificate's key are in here: only for the user running this
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut f = o.open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// port of the web interface and API
    pub port: u16,
    /// listen on every network interface (other devices can connect), not only this computer
    pub network: bool,
    /// token the API asks for (empty = none)
    pub token: String,
    /// ask the unit for its levels
    pub meters: bool,
    /// REW's API address (host:port)
    pub rew: String,
    /// serve the web page over HTTPS with a self-signed certificate
    pub tls: bool,
    /// desktop window: height of the console (0 = default)
    pub console_height: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { port: DEFAULT_PORT, network: false, token: String::new(), meters: true, rew: String::new(), tls: false, console_height: 0.0 }
    }
}

impl Settings {
    fn path(dir: &Path) -> PathBuf {
        dir.join("settings.json")
    }
    pub fn load(dir: &Path) -> Settings {
        std::fs::read_to_string(Self::path(dir)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        let t = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        write_file(&Self::path(dir), t).map_err(|e| e.to_string())
    }
    /// Address the web server binds to.
    pub fn bind(&self) -> String {
        format!("{}:{}", if self.network { "0.0.0.0" } else { "127.0.0.1" }, self.port)
    }
    pub fn token(&self) -> Option<String> {
        let t = self.token.trim();
        (!t.is_empty()).then(|| t.to_string())
    }
}

/// A token set on the web page of a program that got its token at start (web-token.json).
#[derive(Serialize, Deserialize)]
struct WebToken {
    token: String,
    /// the start token it was set instead of
    replaces: String,
}

fn web_token_path(dir: &Path) -> PathBuf {
    dir.join("web-token.json")
}

/// Keep a token set on the web page. The start token itself lives where the program may not
/// write (the service's /etc/default file), so the new one is kept beside it.
pub fn store_web_token(dir: &Path, launch: &str, token: &str) -> Result<(), String> {
    let t = serde_json::to_string_pretty(&WebToken { token: token.into(), replaces: launch.into() }).map_err(|e| e.to_string())?;
    write_file(&web_token_path(dir), t).map_err(|e| format!("the token could not be saved: {e}"))
}

/// The token to ask for. The last change wins: one set on the web page counts as long as the
/// start token is still the one it replaced; editing the start token (a forgotten token, over
/// SSH) puts that one in force and forgets the web page's. An empty start token means none;
/// without a start token, settings.json decides.
pub fn start_token(launch: Option<&str>, st: &Settings, dir: &Path) -> Option<String> {
    let Some(l) = launch else { return st.token() };
    let p = web_token_path(dir);
    if let Some(w) = std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str::<WebToken>(&t).ok()) {
        if w.replaces == l && !w.token.is_empty() {
            return Some(w.token);
        }
        let _ = std::fs::remove_file(&p);
    }
    (!l.is_empty()).then(|| l.to_string())
}

/// This computer's address in the local network, for opening the web page from another device.
/// Prefers the adapter that has a default gateway (the real LAN) over VPN, VirtualBox or Hyper-V ones.
pub fn local_ip() -> Option<String> {
    // cached: finding it runs ipconfig, and the GUI asks every frame while a popover is open
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap();
    if let Some((t, v)) = c.as_ref() {
        if t.elapsed() < Duration::from_secs(30) {
            return v.clone();
        }
    }
    let v = local_ips().into_iter().next();
    *c = Some((Instant::now(), v.clone()));
    v
}

/// All likely LAN addresses of this computer, best first.
pub fn local_ips() -> Vec<String> {
    let mut v: Vec<(u8, String)> = Vec::new();
    #[cfg(windows)]
    for (ip, gw) in ipconfig_adapters() {
        if let Some(rank) = lan_rank(&ip) {
            v.push((if gw { rank } else { rank + 10 }, ip));
        }
    }
    #[cfg(target_os = "linux")]
    for ip in fib_local(&std::fs::read_to_string("/proc/net/fib_trie").unwrap_or_default()) {
        if let Some(rank) = lan_rank(&ip) {
            v.push((rank + 10, ip));
        }
    }
    // the interface the default route uses (may be a VPN); no packet is sent
    if let Some(ip) = std::net::UdpSocket::bind("0.0.0.0:0").ok().and_then(|s| {
        s.connect("192.168.0.1:9").or_else(|_| s.connect("10.0.0.1:9")).ok()?;
        s.local_addr().ok().map(|a| a.ip())
    }) {
        if !ip.is_loopback() && !ip.is_unspecified() {
            let ip = ip.to_string();
            let rank = lan_rank(&ip).unwrap_or(30);
            v.push((rank + 5, ip));
        }
    }
    v.sort_by_key(|x| x.0);
    let mut out: Vec<String> = Vec::new();
    for (_, ip) in v {
        if !out.contains(&ip) {
            out.push(ip);
        }
    }
    out
}

/// 0 for 192.168.x.x, 1 for 10.x.x.x, 2 for 172.16–31.x.x, 3 for other ordinary addresses;
/// None for link-local and carrier-grade NAT (VPNs such as Tailscale) addresses.
fn lan_rank(ip: &str) -> Option<u8> {
    let o: Vec<u8> = ip.split('.').filter_map(|x| x.parse().ok()).collect();
    if o.len() != 4 {
        return None;
    }
    match (o[0], o[1]) {
        (127, _) | (169, 254) | (0, _) => None,
        (100, b) if (64..128).contains(&b) => None,
        (192, 168) => Some(0),
        (10, _) => Some(1),
        (172, b) if (16..32).contains(&b) => Some(2),
        _ => Some(3),
    }
}

/// This computer's own IPv4 addresses in Linux' routing table: the "|-- ADDRESS" lines followed
/// by "/32 host LOCAL".
#[cfg(any(target_os = "linux", test))]
fn fib_local(text: &str) -> Vec<String> {
    let (mut out, mut last) = (Vec::new(), "");
    for l in text.lines().map(str::trim) {
        if let Some(a) = l.strip_prefix("|-- ") {
            last = a;
        } else if l == "/32 host LOCAL" && !out.iter().any(|x| x == last) {
            out.push(last.to_string());
        }
    }
    out
}

/// (IPv4 address, has an IPv4 default gateway) for each adapter `ipconfig` lists.
#[cfg(windows)]
fn ipconfig_adapters() -> Vec<(String, bool)> {
    use std::os::windows::process::CommandExt;
    let Ok(out) = std::process::Command::new("ipconfig").creation_flags(0x0800_0000).output() else {
        return vec![];
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let is_v4 = |t: &str| t.split('.').count() == 4 && t.split('.').all(|x| x.parse::<u8>().is_ok());
    let mut res = Vec::new();
    let (mut ip, mut gw, mut in_gw) = (None::<String>, false, false);
    for line in text.lines().chain(std::iter::once("END")) {
        if !line.starts_with(' ') && !line.trim().is_empty() {
            if let Some(i) = ip.take() {
                res.push((i, gw));
            }
            gw = false;
            in_gw = false;
            continue;
        }
        let (key, val) = match line.split_once(" : ") {
            Some((k, v)) => (k.to_ascii_lowercase(), v.trim()),
            None => (String::new(), line.trim()),
        };
        let val = val.split('(').next().unwrap_or("").trim();
        if !key.is_empty() {
            in_gw = key.contains("gateway");
            if key.contains("ipv4") && is_v4(val) {
                ip = Some(val.to_string());
            }
        }
        if in_gw && is_v4(val) {
            gw = true;
        }
    }
    res
}

/// Whether the firewall rule for this program exists (Windows; always None elsewhere).
pub fn firewall_rule_exists() -> Option<bool> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("netsh")
            .args(["advfirewall", "firewall", "show", "rule", &format!("name={FIREWALL_RULE}")])
            .creation_flags(0x0800_0000) // no console window
            .output()
            .ok()?;
        Some(out.status.success())
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Ask Windows (with its administrator prompt) to let this program through the firewall on
/// private networks. Blocks until the prompt is answered. Ok(true) = the rule is now there.
#[cfg_attr(not(windows), allow(dead_code))] // the firewall buttons are Windows-only
pub fn firewall_allow() -> Result<bool, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let exe = exe.display().to_string();
        let args = format!(
            "advfirewall firewall add rule name=\"{FIREWALL_RULE}\" dir=in action=allow program=\"{exe}\" enable=yes profile=private,domain"
        );
        let ps = format!("Start-Process -FilePath netsh -ArgumentList '{}' -Verb RunAs -Wait -WindowStyle Hidden", args.replace('\'', "''"));
        let st = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .creation_flags(0x0800_0000)
            .status()
            .map_err(|e| e.to_string())?;
        if !st.success() {
            return Err("Windows did not add the rule (the administrator prompt was declined?)".into());
        }
        Ok(firewall_rule_exists().unwrap_or(false))
    }
    #[cfg(not(windows))]
    {
        Err("the firewall button is for Windows; open the port in your system's firewall instead".into())
    }
}

/// Ask Windows (with its administrator prompt) to remove the firewall rule again.
/// Ok(true) = the rule is gone.
#[cfg_attr(not(windows), allow(dead_code))] // the firewall buttons are Windows-only
pub fn firewall_remove() -> Result<bool, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // one administrator prompt for both names (the old one may be left from before the rename)
        let args = format!("/c netsh advfirewall firewall delete rule name=\"{FIREWALL_RULE}\" & netsh advfirewall firewall delete rule name=\"{FIREWALL_RULE_OLD}\"");
        let ps = format!("Start-Process -FilePath cmd -ArgumentList '{}' -Verb RunAs -Wait -WindowStyle Hidden", args.replace('\'', "''"));
        let st = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .creation_flags(0x0800_0000)
            .status()
            .map_err(|e| e.to_string())?;
        if !st.success() {
            return Err("Windows did not remove the rule (the administrator prompt was declined?)".into());
        }
        Ok(!firewall_rule_exists().unwrap_or(true))
    }
    #[cfg(not(windows))]
    {
        Err("the firewall button is for Windows".into())
    }
}

/// Names the HTTPS certificate is made for: localhost, this computer's name and its LAN addresses.
fn cert_names() -> Vec<String> {
    let mut v = vec!["localhost".to_string(), "127.0.0.1".to_string()];
    // a Linux service has no HOSTNAME variable, so the kernel is asked first
    let names = [std::fs::read_to_string("/proc/sys/kernel/hostname").ok(), std::env::var("COMPUTERNAME").ok(), std::env::var("HOSTNAME").ok()];
    for h in names.into_iter().flatten() {
        let h = h.trim().to_lowercase();
        let short = h.split('.').next().unwrap_or("").to_string();
        for n in [h.clone(), short.clone(), format!("{short}.local")] {
            // a certificate takes only ASCII names (Windows allows others)
            if !short.is_empty() && n.is_ascii() && !v.contains(&n) {
                v.push(n);
            }
        }
    }
    for ip in local_ips() {
        if !v.contains(&ip) {
            v.push(ip);
        }
    }
    v
}

/// How long a certificate is valid. Apple's systems refuse server certificates over 825 days.
const CERT_DAYS: i64 = 800;
/// It is replaced at a program start when fewer days than this are left.
const CERT_RENEW_DAYS: i64 = 200;

/// Days since 1970-01-01, today.
fn today() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64 / 86_400).unwrap_or(0)
}

/// (year, month, day) of a day counted from 1970-01-01 (proleptic Gregorian calendar).
fn ymd(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    ((yoe + era * 400 + i64::from(m <= 2)) as i32, m as u8, d as u8)
}

/// The self-signed certificate and key (PEM) for HTTPS, kept in the data folder as
/// tls-cert.pem / tls-key.pem. Made again when this computer got a name or address it does not
/// cover, or when it runs out soon. The names it had are kept, so moving between two networks
/// does not make browsers ask again each time.
pub fn tls_cert(dir: &Path) -> Result<(Vec<u8>, Vec<u8>), String> {
    let (cp, kp, np) = (dir.join("tls-cert.pem"), dir.join("tls-key.pem"), dir.join("tls-names.txt"));
    let mut names = cert_names();
    let now = today();
    // first line "until <day number>", then the names (files from 0.1.0 have no such line)
    if let (Ok(c), Ok(k), Ok(n)) = (std::fs::read(&cp), std::fs::read(&kp), std::fs::read_to_string(&np)) {
        if let Some(until) = n.lines().next().and_then(|l| l.strip_prefix("until ")).and_then(|d| d.trim().parse::<i64>().ok()) {
            let have: Vec<String> = n.lines().skip(1).map(str::to_string).collect();
            if until - now >= CERT_RENEW_DAYS && names.iter().all(|w| have.contains(w)) {
                return Ok((c, k));
            }
            for h in have {
                if names.len() < 40 && !names.contains(&h) {
                    names.push(h);
                }
            }
        }
    }
    let err = |e: rcgen::Error| format!("could not make the certificate: {e}");
    let mut p = rcgen::CertificateParams::new(names.clone()).map_err(err)?;
    // from a month ago: a Pi has no clock of its own and may be behind when it starts
    let until = now + CERT_DAYS - 30;
    let date = |d: i64| {
        let (y, m, d) = ymd(d);
        rcgen::date_time_ymd(y, m, d)
    };
    p.not_before = date(now - 30);
    p.not_after = date(until);
    p.distinguished_name = rcgen::DistinguishedName::new();
    p.distinguished_name.push(rcgen::DnType::CommonName, "openTracksDSP 4x4 (self-signed)");
    p.key_usages = vec![rcgen::KeyUsagePurpose::DigitalSignature];
    p.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
    let key = rcgen::KeyPair::generate().map_err(err)?;
    let cert = p.self_signed(&key).map_err(err)?;
    let (c, k) = (cert.pem().into_bytes(), key.serialize_pem().into_bytes());
    let _ = std::fs::create_dir_all(dir);
    // the list goes first and comes back last: cut off in between, the pair is made again
    let _ = std::fs::remove_file(&np);
    write_file(&cp, &c).map_err(|e| e.to_string())?;
    write_file(&kp, &k).map_err(|e| e.to_string())?;
    let _ = write_file(&np, format!("until {until}\n{}", names.join("\n")));
    Ok((c, k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_in_the_routing_table() {
        let t = "Main:\n  +-- 0.0.0.0/0 3 0 5\n     |-- 0.0.0.0\n        /0 universe UNICAST\n     |-- 192.168.1.0\n        /24 link UNICAST\n     |-- 192.168.1.184\n        /32 host LOCAL\nLocal:\n     |-- 192.168.1.184\n        /32 host LOCAL\n     |-- 192.168.1.255\n        /32 link BROADCAST\n";
        assert_eq!(fib_local(t), ["192.168.1.184"]);
    }

    #[test]
    fn calendar_days() {
        assert_eq!(ymd(0), (1970, 1, 1));
        assert_eq!(ymd(11_016), (2000, 2, 29));
        assert_eq!(ymd(20_810), (2026, 12, 23));
        assert_eq!(ymd(20_819), (2027, 1, 1));
    }

    #[test]
    fn certificate_is_kept_and_renewed() {
        let dir = std::env::temp_dir().join(format!("opentracksdsp-cert-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = tls_cert(&dir).unwrap();
        assert_eq!(tls_cert(&dir).unwrap(), a, "kept while it fits");
        let np = dir.join("tls-names.txt");
        let names = std::fs::read_to_string(&np).unwrap();
        // soon to run out, with a name from another network: made again, and the name stays
        std::fs::write(&np, format!("until {}\n{}\n10.9.8.7", today() + 10, names.lines().skip(1).collect::<Vec<_>>().join("\n"))).unwrap();
        let b = tls_cert(&dir).unwrap();
        assert_ne!(a, b);
        assert!(std::fs::read_to_string(&np).unwrap().lines().any(|l| l == "10.9.8.7"));
        // the list 0.1.0 wrote has no date
        std::fs::write(&np, "localhost").unwrap();
        assert_ne!(tls_cert(&dir).unwrap(), b);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_file_skips_unchanged_and_replaces_whole() {
        let dir = std::env::temp_dir().join(format!("opentracksdsp-write-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.json");
        write_file(&p, "one").unwrap();
        let t1 = std::fs::metadata(&p).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        write_file(&p, "one").unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().modified().unwrap(), t1, "unchanged content must not be written");
        write_file(&p, "two, longer").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "two, longer");
        assert!(!dir.join("x.json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
