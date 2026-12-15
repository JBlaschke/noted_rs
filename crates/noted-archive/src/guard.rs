//! The address rules of the archiver (§8 step 1): which addresses a fetch may reach.

use std::net::IpAddr;

use url::Url;

use crate::ArchiveError;

pub(crate) fn validate_url(url: &Url) -> Result<(), ArchiveError> {
    if !matches!(url.scheme(), "http" | "https") || url.host().is_none() {
        return Err(ArchiveError::BadUrl("expected http or https".into()));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ArchiveError::BadUrl("userinfo is not allowed".into()));
    }
    Ok(())
}

pub(crate) fn display_url(url: &Url) -> String {
    if matches!(url.scheme(), "http" | "https") {
        format!("{}{}", url.origin().ascii_serialization(), url.path())
    } else {
        "unsupported URL".into()
    }
}

/// Whether an address is public: not loopback, private, link-local, unique-local,
/// unspecified, multicast or another special range (IPv4-mapped IPv6 addresses are judged
/// by the IPv4 address inside).
pub fn is_public(addr: IpAddr) -> bool {
    match addr.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (18..20).contains(&b))
                || matches!((a, b, c), (192, 0, 0) | (192, 88, 99)))
        }
        IpAddr::V6(ip) => {
            // Global unicast only; exclude protocol assignments, documentation and 6to4.
            let [a, b, ..] = ip.segments();
            (0x2000..0x4000).contains(&a)
                && !(a == 0x2001 && (b < 0x200 || b == 0xdb8))
                && a != 0x2002
                && !(a == 0x3fff && b < 0x1000)
        }
    }
}

/// Checks the addresses a URL's host resolved to. Unless `allow_private`, a single address
/// that is not public refuses the URL with `ArchiveError::Forbidden`.
pub fn check(url: &Url, addrs: &[IpAddr], allow_private: bool) -> Result<(), ArchiveError> {
    validate_url(url)?;
    if addrs.is_empty() {
        return Err(ArchiveError::Resolve {
            host: url.host_str().unwrap_or_default().into(),
            reason: "no addresses".into(),
        });
    }
    if !allow_private && let Some(&addr) = addrs.iter().find(|addr| !is_public(**addr)) {
        return Err(ArchiveError::Forbidden {
            url: display_url(url),
            addr,
        });
    }
    Ok(())
}
