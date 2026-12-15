use crate::{App, Error, Result};
use axum::{
    extract::{ConnectInfo, Path, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use ipnet::IpNet;
use recado_core::Settings;
use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, SocketAddr},
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Clone)]
pub struct Visitor {
    pub site: Uuid,
    pub settings: Settings,
    pub ip: IpAddr,
    pub agent: Option<String>,
}

pub struct Traffic {
    proxies: Vec<IpNet>,
    header: HeaderName,
    hits: Mutex<HashMap<(Uuid, IpAddr, bool), VecDeque<Instant>>>,
    limits: [usize; 3],
}

impl Traffic {
    pub fn start_expiry(self: &std::sync::Arc<Self>) {
        let weak = std::sync::Arc::downgrade(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            loop {
                tick.tick().await;
                let Some(traffic) = weak.upgrade() else { break };
                traffic.expire(Instant::now());
            }
        });
    }
    fn expire(&self, now: Instant) {
        self.hits.lock().unwrap().retain(|(_, _, write), q| {
            let ttl = Duration::from_secs(if *write { 3600 } else { 60 });
            while q.front().is_some_and(|&t| now.duration_since(t) >= ttl) {
                q.pop_front();
            }
            !q.is_empty()
        });
    }
    pub fn from_env() -> anyhow::Result<Self> {
        fn limit(name: &str, default: usize) -> anyhow::Result<usize> {
            let n = std::env::var(name)
                .ok()
                .map(|s| s.parse::<usize>())
                .transpose()?
                .unwrap_or(default);
            anyhow::ensure!((1..=10000).contains(&n), "invalid {name}");
            Ok(n)
        }
        let proxies = std::env::var("RECADO_TRUSTED_PROXIES")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::parse)
            .collect::<std::result::Result<_, _>>()?;
        let header = std::env::var("RECADO_IP_HEADER")
            .unwrap_or_else(|_| "x-forwarded-for".into())
            .parse()?;
        Ok(Self {
            proxies,
            header,
            hits: Mutex::default(),
            limits: [
                limit("RECADO_READ_PER_MINUTE", 120)?,
                limit("RECADO_WRITE_PER_MINUTE", 5)?,
                limit("RECADO_WRITE_PER_HOUR", 30)?,
            ],
        })
    }
    fn address(&self, mut current: IpAddr, headers: &HeaderMap) -> IpAddr {
        // Walk from the TCP peer toward the client, stopping at the first non-proxy.
        for line in headers
            .get_all(&self.header)
            .iter()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            let Ok(value) = line.to_str() else {
                return current;
            };
            for entry in value.rsplit(',') {
                if !self.proxies.iter().any(|range| range.contains(&current)) {
                    return current;
                }
                let raw = if self.header == header::FORWARDED {
                    let Some(address) = entry
                        .split(';')
                        .filter_map(|s| s.trim().split_once('='))
                        .find(|(key, _)| key.eq_ignore_ascii_case("for"))
                    else {
                        return current;
                    };
                    address.1.trim_matches('"')
                } else {
                    entry.trim()
                };
                let Ok(ip) = raw
                    .parse::<IpAddr>()
                    .or_else(|_| raw.parse::<SocketAddr>().map(|s| s.ip()))
                    .or_else(|_| raw.trim_matches(['[', ']']).parse())
                else {
                    return current;
                };
                current = ip.to_canonical();
            }
        }
        current
    }
    fn allow(&self, site: Uuid, ip: IpAddr, write: bool) -> bool {
        let now = Instant::now();
        let key = (site, ip, write);
        let mut hits = self.hits.lock().unwrap();
        if hits.len() >= 16384 && !hits.contains_key(&key) {
            hits.retain(|(_, _, writes), q| {
                q.back().is_some_and(|&t| {
                    now.duration_since(t).as_secs() < if *writes { 3600 } else { 60 }
                })
            });
            if hits.len() >= 16384 {
                return false;
            }
        }
        let q = hits.entry(key).or_default();
        let ttl = Duration::from_secs(if write { 3600 } else { 60 });
        while q.front().is_some_and(|&t| now.duration_since(t) >= ttl) {
            q.pop_front();
        }
        let [read, minute, hour] = self.limits;
        if if write {
            q.len() >= hour
                || q.iter()
                    .rev()
                    .take_while(|&&t| now.duration_since(t).as_secs() < 60)
                    .count()
                    >= minute
        } else {
            q.len() >= read
        } {
            return false;
        }
        q.push_back(now);
        true
    }
}
pub async fn check(
    State(app): State<App>,
    Path(params): Path<HashMap<String, String>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut req: Request,
    next: Next,
) -> Result<Response> {
    let id = params
        .get("site")
        .and_then(|s| s.parse::<Uuid>().ok())
        .ok_or(Error::INVALID)?;
    let settings = app.db.site(id).get().await?.settings.0;
    let headers = req.headers();
    let origin = headers.get(header::ORIGIN).cloned();
    if headers.get_all(header::ORIGIN).iter().count() > 1
        || origin
            .as_ref()
            .is_some_and(|o| !o.to_str().is_ok_and(|s| settings.allows(s)))
    {
        return Err(Error::DENIED);
    }
    let ip = app.traffic.address(peer.ip().to_canonical(), headers);
    let agent = headers
        .get(header::USER_AGENT)
        .and_then(|x| x.to_str().ok())
        .map(|s| s.chars().take(1024).collect());
    let write = req.method() == Method::POST && !req.uri().path().ends_with("/count");
    let mut response = if req.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else if !app.traffic.allow(id, ip, write) {
        Error(StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED").into_response()
    } else {
        req.extensions_mut().insert(Visitor {
            site: id,
            settings,
            ip,
            agent,
        });
        next.run(req).await
    };
    let out = response.headers_mut();
    out.append(header::VARY, HeaderValue::from_static("Origin"));
    if let Some(value) = origin {
        out.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
        out.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Content-Type"),
        );
        out.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, POST, OPTIONS"),
        );
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_counters_expire_without_capacity_pressure() {
        let t = Traffic::from_env().unwrap();
        let id = Uuid::now_v7();
        let ip = "127.0.0.1".parse().unwrap();
        assert!(t.allow(id, ip, false));
        assert!(t.allow(id, ip, true));
        let now = Instant::now();
        t.expire(now + Duration::from_secs(60));
        assert_eq!(t.hits.lock().unwrap().len(), 1);
        t.expire(now + Duration::from_secs(3600));
        assert!(t.hits.lock().unwrap().is_empty());
    }
}
