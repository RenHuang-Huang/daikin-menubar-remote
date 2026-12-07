//! Client for the HTTP API spoken by Daikin BRP072A42-family Wi-Fi adapters.
//! Independent of Tauri so it can be tested on its own.
//!
//! Errors are returned as stable codes ("timeout", "device:PARAM NG", ...) that the
//! UI translates, so no user-facing text lives in this file.
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use percent_encoding::percent_decode_str;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::task::JoinSet;

pub type Info = HashMap<String, String>;

const CONTROL_KEYS: [&str; 6] = ["pow", "mode", "stemp", "shum", "f_rate", "f_dir"];

/// Cloud relay used for out-of-home control. This is the server that adapters with
/// region code `th` (Asia/Oceania firmware 3.x) poll. It accepts the same commands as
/// the adapter itself, plus `id`, `spw` and `port`.
const CLOUD_BASE: &str = "https://dspsph.com";
const LOCAL_TIMEOUT: u64 = 4000;
const CLOUD_TIMEOUT: u64 = 15000; // the adapter polls the relay, so replies are slow
const PROBE_TIMEOUT: u64 = 2000;

/// Cloud account without the password. Both fields are reported by the adapter itself.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Account {
    pub id: String,
    pub port: String,
}

/// Full cloud credentials. `pw` is the out-of-home password the user chose in the
/// vendor app (not the `pw` value the adapter reports). It lives in the OS keychain
/// and is never sent to the UI.
#[derive(Clone, Debug, PartialEq)]
pub struct Cloud {
    pub id: String,
    pub pw: String,
    pub port: String,
}

/// The unit to talk to: its LAN address plus cloud credentials, if configured.
#[derive(Debug, Clone)]
pub struct Target {
    pub host: String,
    pub cloud: Option<Cloud>,
    /// Use the cloud even when the LAN is reachable (for testing).
    pub force_cloud: bool,
    /// The unit is set up for the cloud, but its stored password could not be read.
    pub cloud_lost: bool,
}

#[derive(Clone, Copy)]
pub enum Route<'a> {
    Local(&'a str),
    Cloud(&'a Cloud),
}

impl Route<'_> {
    fn timeout(&self) -> u64 {
        match self {
            Route::Local(_) => LOCAL_TIMEOUT,
            Route::Cloud(_) => CLOUD_TIMEOUT,
        }
    }
}

#[derive(Serialize, Debug, Clone)]
pub struct Status {
    pub host: String,
    /// "local" or "cloud": which route produced this status.
    pub via: &'static str,
    /// The cloud account the unit is registered under, if any (no password).
    pub account: Option<Account>,
    pub basic: Info,
    pub control: Info,
    pub sensor: Info,
}

#[derive(Serialize, Debug, Clone)]
pub struct Device {
    pub host: String,
    pub name: String,
    pub mac: String,
}

/// LAN requests must not go through a system proxy.
pub fn client() -> Client {
    Client::builder().no_proxy().build().expect("failed to build HTTP client")
}

/// "ret=OK,pow=1,mode=3" -> { ret: "OK", pow: "1", mode: "3" }
pub fn parse(text: &str) -> Info {
    let mut out: Info = text
        .trim()
        .split(',')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    if let Some(name) = out.get_mut("name") {
        let decoded = percent_decode_str(name).decode_utf8().ok().map(|s| s.into_owned());
        if let Some(decoded) = decoded {
            *name = decoded;
        }
    }
    out
}

fn valid_host(host: &str) -> bool {
    host.parse::<Ipv4Addr>().is_ok() || host.parse::<SocketAddrV4>().is_ok()
}

/// The last requests and their raw replies, for troubleshooting. Credentials are masked.
static LOG: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
const LOG_LINES: usize = 80;

/// Hides account IDs and passwords in a query string or a reply.
fn mask(text: &str, separator: char) -> String {
    text.split(separator)
        .map(|field| match field.split_once('=') {
            Some((k @ ("id" | "pw" | "spw"), v)) if !v.is_empty() => format!("{k}=***"),
            _ => field.to_string(),
        })
        .collect::<Vec<_>>()
        .join(&separator.to_string())
}

fn log(route: Route<'_>, path: &str, query: &[(&str, &str)], took: Duration, outcome: &str) {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) % 86400;
    let query = query.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
    let line = format!(
        "{:02}:{:02}:{:02}Z {} {}{}{} -> {}ms {}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60,
        match route {
            Route::Local(_) => "lan",
            Route::Cloud(_) => "cloud",
        },
        path,
        if query.is_empty() { "" } else { "?" },
        mask(&query, '&'),
        took.as_millis(),
        mask(outcome.trim(), ','),
    );
    let mut log = LOG.lock().unwrap();
    if log.len() == LOG_LINES {
        log.pop_front();
    }
    log.push_back(line);
}

/// The request log as text, oldest first.
pub fn debug_log() -> String {
    LOG.lock().unwrap().iter().cloned().collect::<Vec<_>>().join("\n")
}

/// Builds the URL and query for a request over the given route.
fn endpoint<'a>(
    route: Route<'a>,
    path: &str,
    params: &[(&'a str, &'a str)],
) -> Result<(String, Vec<(&'a str, &'a str)>), String> {
    let mut query = params.to_vec();
    match route {
        Route::Local(host) => {
            if !valid_host(host) {
                return Err("bad_host".into());
            }
            Ok((format!("http://{host}{path}"), query))
        }
        Route::Cloud(c) => {
            query.extend([("id", c.id.as_str()), ("spw", c.pw.as_str()), ("port", c.port.as_str())]);
            Ok((format!("{CLOUD_BASE}{path}"), query))
        }
    }
}

/// Sends one request and returns the raw reply text.
async fn fetch(client: &Client, url: String, query: &[(&str, &str)], timeout_ms: u64) -> Result<String, String> {
    client
        .get(url)
        .query(query)
        .timeout(Duration::from_millis(timeout_ms))
        .send()
        .await
        .map_err(|e| if e.is_timeout() { "timeout" } else { "unreachable" }.to_string())?
        .text()
        .await
        .map_err(|_| "bad_response".to_string())
}

fn check(text: &str) -> Result<Info, String> {
    let data = parse(text);
    match data.get("ret").map(String::as_str) {
        Some("OK") => Ok(data),
        other => Err(format!("device:{}", other.unwrap_or("?"))),
    }
}

pub async fn request(
    client: &Client,
    route: Route<'_>,
    path: &str,
    params: &[(&str, &str)],
    timeout_ms: u64,
) -> Result<Info, String> {
    let (url, query) = endpoint(route, path, params)?;
    let started = Instant::now();
    let reply = fetch(client, url, &query, timeout_ms).await;
    log(route, path, params, started.elapsed(), reply.as_deref().unwrap_or_else(|e| e));
    check(&reply?)
}

/// Sends an arbitrary request to the unit and returns the raw reply with credentials
/// masked. For troubleshooting from the diagnostics panel; the request is logged.
pub async fn raw(client: &Client, route: Route<'_>, path_and_query: &str) -> Result<String, String> {
    let (path, query) = path_and_query.trim().split_once('?').unwrap_or((path_and_query.trim(), ""));
    if !path.starts_with('/') || path.contains("..") || path.contains(char::is_whitespace) {
        return Err("bad_path".into());
    }
    let params: Vec<(&str, &str)> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
        .collect();
    let (url, full_query) = endpoint(route, path, &params)?;
    let started = Instant::now();
    let reply = fetch(client, url, &full_query, route.timeout()).await;
    log(route, path, &params, started.elapsed(), reply.as_deref().unwrap_or_else(|e| e));
    reply.map(|text| mask(text.trim(), ','))
}

/// With basic_info already in hand, reads the rest of the status over the same route.
async fn finish_status(
    client: &Client,
    route: Route<'_>,
    host: &str,
    mut basic: Info,
) -> Result<Status, String> {
    let t = route.timeout();
    let (control, sensor) = tokio::try_join!(
        request(client, route, "/aircon/get_control_info", &[], t),
        request(client, route, "/aircon/get_sensor_info", &[], t),
    )?;
    // Never forward password-like fields to the UI.
    basic.remove("pw");
    let id = basic.remove("id").unwrap_or_default();
    let port = basic.get("port").cloned().unwrap_or_else(|| "30050".into());
    let account = (!id.is_empty()).then_some(Account { id, port });
    let via = match route {
        Route::Local(_) => "local",
        Route::Cloud(_) => "cloud",
    };
    Ok(Status { host: host.to_string(), via, account, basic, control, sensor })
}

async fn status_via(client: &Client, route: Route<'_>, host: &str) -> Result<Status, String> {
    let basic = request(client, route, "/common/basic_info", &[], route.timeout()).await?;
    finish_status(client, route, host, basic).await
}

/// Checks that the credentials are accepted by the cloud before they are stored.
pub async fn verify_cloud(client: &Client, cloud: &Cloud) -> Result<(), String> {
    request(client, Route::Cloud(cloud), "/common/basic_info", &[], CLOUD_TIMEOUT)
        .await
        .map(|_| ())
        .map_err(|e| if e.contains("ACCOUNT NG") { "bad_account".into() } else { e })
}

/// Tries the LAN first; if that fails and cloud credentials exist, falls back to the cloud.
pub async fn status(client: &Client, target: &Target) -> Result<Status, String> {
    if let (true, Some(cloud)) = (target.force_cloud, &target.cloud) {
        return status_via(client, Route::Cloud(cloud), &target.host).await;
    }
    let local = Route::Local(&target.host);
    match request(client, local, "/common/basic_info", &[], PROBE_TIMEOUT).await {
        Ok(basic) => finish_status(client, local, &target.host, basic).await,
        Err(local_err) => match &target.cloud {
            Some(cloud) => status_via(client, Route::Cloud(cloud), &target.host)
                .await
                .map_err(|e| format!("cloud_failed:{e}")),
            // Say so when the cloud would have been used but the password is gone,
            // so the UI can ask the user to sign in again.
            None if target.cloud_lost => Err("no_cloud_pw".into()),
            None => Err(local_err),
        },
    }
}

/// set_control_info needs the full parameter set every time, so changes are merged
/// into the current state before being written back.
pub fn merge_control(current: &Info, changes: &Info) -> Info {
    // Send only the fields the unit itself reports: some indoor units expose no
    // f_rate / f_dir at all.
    let mut next: Info = CONTROL_KEYS
        .iter()
        .filter_map(|k| current.get(*k).map(|v| (k.to_string(), v.clone())))
        .collect();

    if let Some(mode) = changes.get("mode").filter(|m| Some(*m) != current.get("mode")) {
        // On a mode change, restore that mode's last settings (dt3 = last cooling
        // temperature, ...). Auto mode is stored under index 1.
        let idx = if matches!(mode.as_str(), "0" | "1" | "7") { "1" } else { mode.as_str() };
        for (key, prefix) in [("stemp", "dt"), ("shum", "dh"), ("f_rate", "dfr"), ("f_dir", "dfd")] {
            if let Some(v) = current.get(&format!("{prefix}{idx}")) {
                next.insert(key.to_string(), v.clone());
            }
        }
    }
    for (k, v) in changes {
        if CONTROL_KEYS.contains(&k.as_str()) {
            next.insert(k.clone(), v.clone());
        }
    }
    next
}

pub async fn set_control(client: &Client, target: &Target, via: &str, changes: &Info) -> Result<Status, String> {
    let route = match (via, &target.cloud) {
        ("cloud", Some(cloud)) => Route::Cloud(cloud),
        ("cloud", None) => return Err("no_cloud".into()),
        _ => Route::Local(&target.host),
    };
    let t = route.timeout();
    let current = request(client, route, "/aircon/get_control_info", &[], t).await?;
    let next = merge_control(&current, changes);
    let params: Vec<(&str, &str)> = CONTROL_KEYS
        .iter()
        .filter_map(|k| next.get(*k).map(|v| (*k, v.as_str())))
        .collect();
    request(client, route, "/aircon/set_control_info", &params, t).await?;
    status_via(client, route, &target.host).await
}

/// First three octets of the primary interface (e.g. 192.168.1). No packet is sent.
fn local_base() -> Option<[u8; 3]> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(ip) => {
            let o = ip.octets();
            Some([o[0], o[1], o[2]])
        }
        IpAddr::V6(_) => None,
    }
}

/// UDP broadcast discovery, as done by the vendor app.
async fn udp_discover(base: Option<[u8; 3]>) -> Vec<String> {
    let Ok(sock) = tokio::net::UdpSocket::bind("0.0.0.0:30000").await else {
        return vec![];
    };
    let _ = sock.set_broadcast(true);
    let msg = b"DAIKIN_UDP/common/basic_info";
    let _ = sock.send_to(msg, "255.255.255.255:30050").await;
    if let Some([a, b, c]) = base {
        let _ = sock.send_to(msg, format!("{a}.{b}.{c}.255:30050")).await;
    }
    let mut found = vec![];
    let mut buf = [0u8; 1024];
    let deadline = tokio::time::Instant::now() + Duration::from_millis(1500);
    while let Ok(Ok((n, addr))) = tokio::time::timeout_at(deadline, sock.recv_from(&mut buf)).await {
        if String::from_utf8_lossy(&buf[..n]).contains("ret=OK") {
            found.push(addr.ip().to_string());
        }
    }
    found
}

/// UDP broadcast plus a sweep of the local /24. Firewalls often drop the UDP replies,
/// so both are done.
pub async fn discover(client: &Client) -> Vec<Device> {
    let base = local_base();
    let mut hosts: BTreeSet<String> = udp_discover(base).await.into_iter().collect();
    if let Some([a, b, c]) = base {
        hosts.extend((1..=254).map(|i| format!("{a}.{b}.{c}.{i}")));
    }

    let mut tasks = JoinSet::new();
    for host in hosts {
        let client = client.clone();
        tasks.spawn(async move {
            // Not logged: a sweep is 254 requests, nearly all of them failures.
            let url = format!("http://{host}/common/basic_info");
            let info = check(&fetch(&client, url, &[], 1500).await.ok()?).ok()?;
            (info.get("type").map(String::as_str) == Some("aircon")).then(|| Device {
                name: info.get("name").cloned().unwrap_or_else(|| host.clone()),
                mac: info.get("mac").cloned().unwrap_or_default(),
                host,
            })
        });
    }
    let mut devices = vec![];
    while let Some(result) = tasks.join_next().await {
        if let Ok(Some(device)) = result {
            devices.push(device);
        }
    }
    devices.sort_by(|a, b| a.host.cmp(&b.host));
    devices
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Starts a fake adapter and returns its "127.0.0.1:port".
    fn mock() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = listener.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            let mut s = parse(
                "pow=0,mode=3,adv=,stemp=26.0,shum=0,dt1=25.0,dt2=M,dt3=26.0,dt4=22.0,dt6=--,\
                 dh1=AUTO,dh2=50,dh3=0,dh4=0,dh6=0,dfr1=A,dfr2=A,dfr3=A,dfr4=5,dfr6=5,\
                 dfd1=0,dfd2=0,dfd3=0,dfd4=0,dfd6=0,f_rate=A,f_dir=0",
            );
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let target = req.split_whitespace().nth(1).unwrap_or("/");
                let (path, query) = target.split_once('?').unwrap_or((target, ""));
                let body = match path {
                    "/common/basic_info" => {
                        "ret=OK,type=aircon,name=%E5%AE%A2%E5%BB%B3%E5%86%B7%E6%B0%A3,port=30050,id=user1,pw=secret,mac=001122334455".to_string()
                    }
                    "/aircon/get_sensor_info" => "ret=OK,htemp=27.5,hhum=-,otemp=31.0,err=0".to_string(),
                    "/aircon/get_control_info" => {
                        let mut pairs: Vec<String> = s.iter().map(|(k, v)| format!("{k}={v}")).collect();
                        pairs.sort();
                        format!("ret=OK,{}", pairs.join(","))
                    }
                    "/aircon/set_control_info" => {
                        let q: Info = query
                            .split('&')
                            .filter_map(|p| p.split_once('='))
                            .map(|(k, v)| (k.to_string(), v.to_string()))
                            .collect();
                        if CONTROL_KEYS.iter().all(|k| q.contains_key(*k)) {
                            let m = match q["mode"].as_str() {
                                "0" | "7" => "1".to_string(),
                                other => other.to_string(),
                            };
                            for (key, prefix) in [("stemp", "dt"), ("shum", "dh"), ("f_rate", "dfr"), ("f_dir", "dfd")] {
                                s.insert(format!("{prefix}{m}"), q[key].clone());
                            }
                            s.extend(q);
                            "ret=OK,adv=".to_string()
                        } else {
                            "ret=PARAM NG".to_string()
                        }
                    }
                    _ => "ret=PARAM NG".to_string(),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
            }
        });
        host
    }

    fn changes(pairs: &[(&str, &str)]) -> Info {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn parses_response() {
        let info = parse("ret=OK,pow=1,adv=,name=%E5%AE%A2%E5%BB%B3");
        assert_eq!(info["ret"], "OK");
        assert_eq!(info["adv"], "");
        assert_eq!(info["name"], "客廳");
    }

    #[test]
    fn skips_fields_the_unit_does_not_report() {
        // Real response from a unit that exposes no f_rate / f_dir
        let current = parse(
            "ret=OK,pow=1,mode=3,adv=,stemp=26.0,shum=0,dt1=25.0,dt2=M,dt3=26.0,dt4=25.0,dt5=25.0,dt7=25.0,\
             dh1=AUTO,dh2=50,dh3=0,dh4=0,dh5=0,dh7=AUTO,dhh=50,b_mode=3,b_stemp=26.0,b_shum=0,alert=255",
        );
        let next = merge_control(&current, &changes(&[("stemp", "25")]));
        assert_eq!(next, changes(&[("pow", "1"), ("mode", "3"), ("stemp", "25"), ("shum", "0")]));

        let next = merge_control(&current, &changes(&[("mode", "2")]));
        assert_eq!(next, changes(&[("pow", "1"), ("mode", "2"), ("stemp", "M"), ("shum", "50")]));
    }

    #[tokio::test]
    async fn controls_the_unit() {
        let host = mock();
        let host = Target { host, cloud: None, force_cloud: false, cloud_lost: false };
        let via = "local";
        let c = client();

        let st = status(&c, &host).await.unwrap();
        assert_eq!(st.basic["name"], "客廳冷氣");
        assert_eq!(st.via, "local");
        // The account is reported; the password never is.
        assert_eq!(st.account, Some(Account { id: "user1".into(), port: "30050".into() }));
        assert!(!st.basic.contains_key("pw") && !st.basic.contains_key("id"));
        assert_eq!(st.control["pow"], "0");
        assert_eq!(st.sensor["htemp"], "27.5");

        let st = set_control(&c, &host, via, &changes(&[("pow", "1")])).await.unwrap();
        assert_eq!(st.control["pow"], "1");
        assert_eq!(st.control["stemp"], "26.0", "changing power must not touch the temperature");

        let st = set_control(&c, &host, via, &changes(&[("stemp", "24")])).await.unwrap();
        assert_eq!(st.control["stemp"], "24");

        // Dry: temperature becomes "M", humidity 50
        let st = set_control(&c, &host, via, &changes(&[("mode", "2")])).await.unwrap();
        assert_eq!(st.control["stemp"], "M");
        assert_eq!(st.control["shum"], "50");

        // Fan: temperature is "--"; checks special characters survive the query string
        let st = set_control(&c, &host, via, &changes(&[("mode", "6")])).await.unwrap();
        assert_eq!(st.control["stemp"], "--");

        // Heat: restores the last 22 degrees and fan rate 5
        let st = set_control(&c, &host, via, &changes(&[("mode", "4")])).await.unwrap();
        assert_eq!(st.control["stemp"], "22.0");
        assert_eq!(st.control["f_rate"], "5");

        // Back to cool: remembers the 24 set above
        let st = set_control(&c, &host, via, &changes(&[("mode", "3")])).await.unwrap();
        assert_eq!(st.control["stemp"], "24");

        // Auto: uses dt1
        let st = set_control(&c, &host, via, &changes(&[("mode", "0")])).await.unwrap();
        assert_eq!(st.control["stemp"], "25.0");

        // Unknown fields are never sent
        let st = set_control(&c, &host, via, &changes(&[("evil", "1"), ("f_dir", "3")])).await.unwrap();
        assert_eq!(st.control["f_dir"], "3");
        assert!(!st.control.contains_key("evil"));
    }

    #[test]
    fn masks_credentials_in_the_log() {
        assert_eq!(mask("pow=1&id=user1&spw=secret&port=30050", '&'), "pow=1&id=***&spw=***&port=30050");
        assert_eq!(mask("ret=OK,id=user1,pw=secret,name=x,pw=", ','), "ret=OK,id=***,pw=***,name=x,pw=");

        let cloud = Cloud { id: "user1".into(), pw: "secret".into(), port: "30050".into() };
        log(Route::Cloud(&cloud), "/common/basic_info", &[("id", "user1"), ("spw", "secret")], Duration::from_millis(5), "ret=OK,id=user1,pw=secret");
        let text = debug_log();
        assert!(text.contains("cloud /common/basic_info?id=***&spw=*** -> 5ms ret=OK,id=***,pw=***"), "{text}");
        assert!(!text.contains("secret") && !text.contains("user1"));
    }

    #[tokio::test]
    async fn sends_raw_requests() {
        let host = mock();
        let c = client();
        let reply = raw(&c, Route::Local(&host), "/common/basic_info").await.unwrap();
        assert!(reply.starts_with("ret=OK,type=aircon"), "{reply}");
        assert!(reply.contains("id=***") && reply.contains("pw=***") && !reply.contains("secret"));

        // A failed command still comes back as text, so it can be inspected
        assert_eq!(raw(&c, Route::Local(&host), "/aircon/set_control_info?pow=1").await.unwrap(), "ret=PARAM NG");
        let ok = raw(&c, Route::Local(&host), "/aircon/set_control_info?pow=1&mode=3&stemp=--&shum=0&f_rate=A&f_dir=0").await.unwrap();
        assert_eq!(ok, "ret=OK,adv=");
        assert_eq!(raw(&c, Route::Local(&host), "aircon/x").await.unwrap_err(), "bad_path");
        assert_eq!(raw(&c, Route::Local(&host), "/../x").await.unwrap_err(), "bad_path");
    }

    #[test]
    fn builds_cloud_requests() {
        let cloud = Cloud { id: "user1".into(), pw: "secret".into(), port: "30051".into() };
        let (url, query) = endpoint(Route::Cloud(&cloud), "/aircon/set_control_info", &[("pow", "1")]).unwrap();
        assert_eq!(url, "https://dspsph.com/aircon/set_control_info");
        assert_eq!(query, [("pow", "1"), ("id", "user1"), ("spw", "secret"), ("port", "30051")]);

        let (url, query) = endpoint(Route::Local("192.168.1.50"), "/aircon/get_control_info", &[]).unwrap();
        assert_eq!(url, "http://192.168.1.50/aircon/get_control_info");
        assert!(query.is_empty());
    }

    #[tokio::test]
    async fn rejects_bad_input() {
        let c = client();
        let req = |host: &'static str, path: &'static str| {
            let c = c.clone();
            async move { request(&c, Route::Local(host), path, &[], 2000).await }
        };
        assert_eq!(req("example.com", "/x").await.unwrap_err(), "bad_host");
        // Windows waits out a refused local connection, so it may report a timeout.
        assert!(matches!(req("127.0.0.1:1", "/x").await.unwrap_err().as_str(), "unreachable" | "timeout"));

        let host = mock();
        assert!(request(&c, Route::Local(&host), "/nope", &[], 2000).await.unwrap_err().contains("PARAM NG"));

        // LAN unreachable and no cloud credentials: the LAN error is reported
        let offline = Target { host: "127.0.0.1:1".into(), cloud: None, force_cloud: false, cloud_lost: false };
        // Windows waits out a refused local connection, so it may report a timeout.
        assert!(matches!(status(&c, &offline).await.unwrap_err().as_str(), "unreachable" | "timeout"));
        assert_eq!(set_control(&c, &offline, "cloud", &changes(&[])).await.unwrap_err(), "no_cloud");

        // Set up for the cloud but the stored password is unreadable: ask to sign in again
        let lost = Target { cloud_lost: true, ..offline };
        assert_eq!(status(&c, &lost).await.unwrap_err(), "no_cloud_pw");
    }
}
