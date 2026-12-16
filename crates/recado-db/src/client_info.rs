//! Offline, write-time metadata. Public responses never serialize a location directly.
mod xdb;
use maxminddb::{Reader, geoip2};
use serde::{Deserialize, Serialize};
use std::{net::IpAddr, path::Path};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct Software {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

impl Software {
    fn new(name: &str, version: &str) -> Option<Self> {
        if matches!(name, "" | "UNKNOWN") {
            return None;
        }
        let version = version.trim_start_matches("NT ").replace('_', ".");
        let valid = version.len() <= 64
            && version
                .split('.')
                .all(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()));
        Some(Self {
            name: name.into(),
            version: valid.then_some(version),
        })
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct Device {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os: Option<Software>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub browser: Option<Software>,
}

impl Device {
    pub fn parse(ua: &str) -> Option<Self> {
        let parsed = woothee::parser::Parser::new().parse(ua)?;
        let os = match parsed.os {
            "iPhone" | "iPad" | "iPod" => "iOS",
            "Mac OSX" | "Mac OS X" => "macOS",
            s if s.starts_with("Windows ") && parsed.os_version.starts_with("NT ") => "Windows",
            s => s,
        };
        let os = Software::new(os, &parsed.os_version);
        let browser = Software::new(parsed.name, parsed.version);
        (os.is_some() || browser.is_some()).then_some(Self { os, browser })
    }

    pub fn public(&self) -> Self {
        let mut device = self.clone();
        for software in [&mut device.os, &mut device.browser].into_iter().flatten() {
            if let Some(v) = &mut software.version
                && let Some(end) = v.find('.')
            {
                v.truncate(end);
            }
        }
        device
    }
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct Location {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub isp: Option<String>,
}

impl Location {
    pub fn public(&self) -> Option<String> {
        match (&self.country, &self.region) {
            (Some(c), Some(r)) if c != r => Some(format!("{c} · {r}")),
            (c, r) => c.clone().or_else(|| r.clone()),
        }
    }
}

type Db = Reader<Vec<u8>>;

pub(crate) struct Metadata {
    pub ip: Option<ipnet::IpNet>,
    pub agent: Option<String>,
    pub device: Option<sqlx::types::Json<Device>>,
    pub location: Option<sqlx::types::Json<Location>>,
}
#[derive(Default)]
pub struct Databases {
    geo: Option<Db>,
    isp: Option<Db>,
    v4: Option<xdb::Xdb>,
    v6: Option<xdb::Xdb>,
}

fn open(path: &Path, supported: &[&str]) -> Result<Db, String> {
    let db = Db::open_readfile(path).map_err(|e| format!("{}: {e}", path.display()))?;
    db.verify()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !supported.contains(&db.metadata.database_type.as_str()) {
        return Err(format!(
            "{}: expected {} database",
            path.display(),
            supported.join(" or ")
        ));
    }
    Ok(db)
}

fn label(names: &geoip2::Names<'_>) -> Option<String> {
    [names.simplified_chinese, names.english]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(str::to_owned)
}

impl Databases {
    pub(crate) fn prepare(
        &self,
        policy: &recado_core::Settings,
        ip: Option<IpAddr>,
        agent: Option<String>,
    ) -> Metadata {
        let ip = ip.filter(|_| policy.save_location);
        let agent = agent.filter(|_| policy.save_device);
        Metadata {
            ip: ip.map(Into::into),
            device: agent
                .as_deref()
                .and_then(Device::parse)
                .map(sqlx::types::Json),
            location: ip.and_then(|ip| self.lookup(ip)).map(sqlx::types::Json),
            agent,
        }
    }
    pub fn from_env() -> Result<Self, String> {
        let geo = std::env::var_os("RECADO_GEOIP_DATABASE");
        let isp = std::env::var_os("RECADO_ISP_DATABASE");
        let mut db = Self {
            geo: geo
                .as_deref()
                .map(|path| {
                    open(
                        path.as_ref(),
                        &[
                            "GeoLite2-City",
                            "GeoIP2-City",
                            "GeoLite2-Country",
                            "GeoIP2-Country",
                        ],
                    )
                })
                .transpose()?,
            isp: isp
                .as_deref()
                .map(|path| open(path.as_ref(), &["GeoIP2-ISP"]))
                .transpose()?,
            ..Self::default()
        };
        let enabled = std::env::var_os("RECADO_XDB_ENABLED")
            .map(|v| {
                v.to_str()
                    .and_then(|s| s.parse::<bool>().ok())
                    .ok_or("RECADO_XDB_ENABLED must be true or false")
            })
            .transpose()?
            .unwrap_or(true);
        // Both MMDB overrides together make the bundled files unnecessary.
        if enabled && (db.geo.is_none() || db.isp.is_none()) {
            let load = |family| {
                let path = std::env::var_os(format!("RECADO_XDB_V{family}"))
                    .map(std::path::PathBuf::from)
                    .or_else(|| {
                        option_env!("RECADO_BUNDLED_XDB")
                            .map(|dir| Path::new(dir).join(format!("ip2region_v{family}.xdb")))
                    });
                path.as_deref()
                    .map(|p| xdb::Xdb::open(p, family))
                    .transpose()
            };
            db.v4 = load(4)?;
            db.v6 = load(6)?;
        }
        Ok(db)
    }

    pub(crate) fn geo_available(&self) -> bool {
        self.geo.is_some() || self.v4.is_some() || self.v6.is_some()
    }

    pub(crate) fn isp_available(&self) -> bool {
        self.isp.is_some() || self.v4.is_some() || self.v6.is_some()
    }

    pub fn lookup(&self, ip: IpAddr) -> Option<Location> {
        let ip = ip.to_canonical();
        if !recado_core::public_ip(ip) {
            return None;
        }
        let xdb = if ip.is_ipv4() { &self.v4 } else { &self.v6 };
        let mut out = xdb
            .as_ref()
            .and_then(|xdb| xdb.lookup(ip))
            .unwrap_or_default();
        // A configured override is authoritative even on a miss. Do not
        // combine an MMDB country with an unrelated bundled city or region.
        if self.geo.is_some() {
            out = Location {
                isp: out.isp,
                ..Location::default()
            };
        }
        if self.isp.is_some() {
            out.isp = None;
        }
        if let Some(db) = &self.geo
            && let Ok(hit) = db.lookup(ip)
            && let Ok(Some(row)) = hit.decode::<geoip2::City>()
        {
            out.country = label(&row.country.names);
            out.region = row.subdivisions.first().and_then(|s| label(&s.names));
            out.city = label(&row.city.names);
        }
        if let Some(db) = &self.isp
            && let Ok(hit) = db.lookup(ip)
            && let Ok(Some(row)) = hit.decode::<geoip2::Isp>()
        {
            out.isp = row
                .isp
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
        }
        (out != Location::default()).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn public_ip(ip: IpAddr) -> bool {
        recado_core::public_ip(ip.to_canonical())
    }

    #[test]
    fn nix_snapshot_has_both_address_families() {
        // Cargo-only builds do not download or bundle geographic data.
        if option_env!("RECADO_BUNDLED_XDB").is_none() {
            return;
        }
        let db = Databases::from_env().unwrap();
        for ip in ["223.5.5.5", "2400:3200::1", "::ffff:223.5.5.5"] {
            let row = db.lookup(ip.parse().unwrap()).unwrap();
            assert_eq!(row.public().as_deref(), Some("中国 · 浙江省"));
            assert_eq!(row.city.as_deref(), Some("杭州市"));
            assert_eq!(row.isp.as_deref(), Some("阿里"));
        }
        assert!(db.lookup("127.0.0.1".parse().unwrap()).is_none());
    }

    #[test]
    fn public_device_has_only_major_versions() {
        let d = Device::parse("Mozilla/5.0 (Linux; Android 14.1; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.6723.91 Mobile Safari/537.36").unwrap();
        assert_eq!(
            d.browser.as_ref().unwrap().version.as_deref(),
            Some("130.0.6723.91")
        );
        assert_eq!(
            serde_json::to_value(d.public()).unwrap(),
            serde_json::json!({"os":{"name":"Android","version":"14"},"browser":{"name":"Chrome","version":"130"}})
        );
        assert!(Device::parse("unrecognized-private-input").is_none());
    }

    #[test]
    fn no_city_or_isp_in_public_address() {
        let mut location = Location {
            city: Some("杭州".into()),
            isp: Some("private".into()),
            ..Location::default()
        };
        assert_eq!(location.public(), None);
        location.country = Some("中国".into());
        assert_eq!(location.public().as_deref(), Some("中国"));
        location.region = Some("浙江".into());
        assert_eq!(location.public().as_deref(), Some("中国 · 浙江"));
        location.country = location.region.clone();
        assert_eq!(location.public().as_deref(), Some("浙江"));
    }

    #[test]
    fn special_networks_do_not_get_locations() {
        for ip in [
            "127.0.0.1",
            "0.0.0.0",
            "100.64.0.5",
            "10.1.1.1",
            "169.254.1.3",
            "192.0.2.12",
            "::1",
            "fc00::1",
            "ff00::1",
            "2001:db8::1",
            "::ffff:192.168.1.2",
        ] {
            assert!(!public_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "::ffff:8.8.8.8", "2606:4700:4700::1111"] {
            assert!(public_ip(ip.parse().unwrap()), "{ip}");
        }
    }
}
