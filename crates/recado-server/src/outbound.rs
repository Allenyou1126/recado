//! Operator-controlled network boundary shared by SMTP and HTTP deliveries.
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::{
    aead,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::HashSet,
    net::{IpAddr, SocketAddr},
    time::Duration,
};
use uuid::Uuid;

pub struct Vault(Option<aead::LessSafeKey>);
impl Vault {
    pub fn from_env() -> anyhow::Result<Self> {
        let Some(s) = std::env::var_os("RECADO_MASTER_KEY") else {
            return Ok(Self(None));
        };
        let bytes = STANDARD
            .decode(s.as_encoded_bytes())
            .map_err(|_| anyhow::anyhow!("RECADO_MASTER_KEY must be base64"))?;
        let key = aead::UnboundKey::new(&aead::AES_256_GCM, &bytes)
            .map_err(|_| anyhow::anyhow!("RECADO_MASTER_KEY must decode to 32 bytes"))?;
        Ok(Self(Some(aead::LessSafeKey::new(key))))
    }
    pub fn configured(&self) -> bool {
        self.0.is_some()
    }
    pub fn seal<T: Serialize>(&self, site: Uuid, purpose: &str, item: &T) -> Option<Vec<u8>> {
        let mut bytes = serde_json::to_vec(item).ok()?;
        let mut nonce = [0u8; 12];
        SystemRandom::new().fill(&mut nonce).ok()?;
        self.0
            .as_ref()?
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key(nonce),
                aead::Aad::from(format!("{site}:{purpose}")),
                &mut bytes,
            )
            .ok()?;
        let mut output = nonce.to_vec();
        output.append(&mut bytes);
        Some(output)
    }
    pub fn open<T: DeserializeOwned>(
        &self,
        site: Uuid,
        purpose: &str,
        mut bytes: Vec<u8>,
    ) -> Option<T> {
        let (nonce, data) = bytes.split_at_mut_checked(12)?;
        let decrypted = self
            .0
            .as_ref()?
            .open_in_place(
                aead::Nonce::try_assume_unique_for_key(nonce).ok()?,
                aead::Aad::from(format!("{site}:{purpose}")),
                data,
            )
            .ok()?;
        serde_json::from_slice(decrypted).ok()
    }
}

pub struct Network(HashSet<SocketAddr>);
impl Network {
    pub async fn https(&self, destination: &str) -> Result<reqwest::RequestBuilder, &'static str> {
        let url = recado_core::http_url(destination)
            .filter(|u| u.scheme() == "https" && u.fragment().is_none())
            .ok_or("DESTINATION_DENIED")?;
        let host = url
            .host_str()
            .ok_or("DESTINATION_DENIED")?
            .trim_matches(['[', ']']);
        let addr = self.resolve(host, url.port().unwrap_or(443)).await?;
        let mut client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
            .user_agent(concat!("Recado/", env!("CARGO_PKG_VERSION")))
            .resolve(host, addr);
        if let Some(path) = std::env::var_os("RECADO_HTTP_CA") {
            let bytes = std::fs::read(path).map_err(|_| "TLS_CONFIG")?;
            client = client.add_root_certificate(
                reqwest::Certificate::from_pem(&bytes).map_err(|_| "TLS_CONFIG")?,
            );
        }
        Ok(client.build().map_err(|_| "TLS_CONFIG")?.post(url))
    }
    pub fn from_env() -> anyhow::Result<Self> {
        let value = std::env::var("RECADO_OUTBOUND_ALLOW").unwrap_or_default();
        Ok(Self(
            value
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::parse)
                .collect::<Result<_, _>>()?,
        ))
    }
    /// Return a pinned numeric socket. Transports must not perform a second DNS lookup.
    pub async fn resolve(&self, host: &str, port: u16) -> Result<SocketAddr, &'static str> {
        if port == 0
            || host.is_empty()
            || host.contains(['/', '@', '\\', '%'])
            || host.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err("DESTINATION_DENIED");
        }
        let mut addresses = tokio::time::timeout(
            Duration::from_secs(5),
            tokio::net::lookup_host((host, port)),
        )
        .await
        .map_err(|_| "DNS_FAILED")?
        .map_err(|_| "DNS_FAILED")?;
        let addr = addresses.next().ok_or("DNS_FAILED")?;
        for candidate in std::iter::once(addr).chain(addresses) {
            if !self.0.contains(&candidate) && !public(candidate.ip().to_canonical()) {
                return Err("DESTINATION_DENIED");
            }
        }
        Ok(addr)
    }
}
fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let [first, second, third, _] = a.octets();
            !a.is_private()
                && !a.is_loopback()
                && !a.is_link_local()
                && !a.is_documentation()
                && first != 0
                && first < 224
                && !matches!(
                    (first, second, third),
                    (100, 64..=127, _) | (192, 0, 0) | (192, 88, 99) | (198, 18..=19, _)
                )
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            (0x2000..=0x3fff).contains(&s[0])
                && !matches!(
                    (s[0], s[1]),
                    (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
                )
        }
    }
}
